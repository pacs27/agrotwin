"""Aligns a flight's photographs: where each was taken from and how its camera sees (structure
from motion), with COLMAP through pycolmap (BSD-3-Clause), and how each other band of a capture
lines up with the band that was aligned.

Run by `drone/align@1` (plugins/drone/src/solve.rs) as

    python align.py job.json out_dir

`job.json` names the photographs of the band to align (`primary`), each with where its GPS put it
(`prior`, metres in a local frame: east, north, up) and, when its metadata says, its camera
(`camera`: fx, fy, cx, cy in pixels; else `focal`, the EXIF tags' focal length in pixels, a start
the alignment refines), and the photographs of every other band of the same
captures (`bands`), and what the machine gives it (`threads`, `memory` in bytes: the user's
Resources). It writes `out_dir/solution.json`:

- `cameras`: COLMAP's OPENCV model of each camera, `params` = fx, fy, cx, cy, k1, k2, p1, p2.
- `images`: each aligned photograph's camera and pose, `rotation` (row-major 3x3) and
  `translation` taking a point of the local frame into the camera (x right, y down, z ahead).
- `points`: the points seen in several photographs, x, y, z in the local frame and their mean
  reprojection error in pixels.
- `homographies`: for each other band, the 3x3 matrix (row-major) taking a pixel of the aligned
  band's photograph to the same place in that band's photograph of the same capture.

Errors are printed as one JSON line `{"detail": ..., "fix": ...}` on stderr, exit code 2.
"""

from __future__ import annotations

import json
import math
import sys
import tempfile
from pathlib import Path


def fail(detail: str, fix: str) -> None:
    print(json.dumps({"detail": detail, "fix": fix}), file=sys.stderr)
    sys.exit(2)


try:
    import numpy as np
    import pycolmap
except ImportError as e:  # pragma: no cover - depends on the interpreter
    fail(
        f"the photographs cannot be aligned: {e}",
        "install COLMAP's Python package for the interpreter agrotwin uses: "
        "`uv pip install pycolmap` (or `pip install 'agrotwin[drone]'`), "
        "or point AGROTWIN_PYTHON at one that has it",
    )

MAX_POINTS = 400_000
# The longest side COLMAP finds features on; it scales them back to the photograph itself.
MAX_IMAGE_SIZE = 3200
# Bytes a thread of CPU SIFT holds per pixel it works on (its float scale pyramid).
SIFT_BYTES = 48


def threads(job: dict) -> int:
    """Threads the machine's Resources give the alignment (every core when the job says not)."""
    return int(job.get("threads", -1))


def sift_threads(job: dict) -> int:
    """As many SIFT threads as fit in the job's memory, at most `threads(job)`."""
    n = threads(job)
    memory = job.get("memory")
    size = job["primary"][0].get("size")
    if not memory or not size:
        return n
    scale = min(1.0, MAX_IMAGE_SIZE / max(size))
    per_thread = SIFT_BYTES * size[0] * size[1] * scale * scale
    fit = max(1, int(0.7 * memory // per_thread))
    return fit if n <= 0 else min(n, fit)


def log(message: str) -> None:
    print(message, file=sys.stderr, flush=True)


def spacing(priors: np.ndarray) -> float:
    """The median distance from each capture to its nearest neighbour, in metres."""
    if len(priors) < 2:
        return 10.0
    xy = priors[:, :2]
    d = np.sqrt(((xy[:, None, :] - xy[None, :, :]) ** 2).sum(-1))
    np.fill_diagonal(d, np.inf)
    return float(np.median(d.min(1)))


def extract(db_path: Path, folder: Path, job: dict) -> None:
    names = [p["name"] for p in job["primary"]]
    reader = pycolmap.ImageReaderOptions()
    reader.camera_model = "OPENCV"
    known = job["primary"][0].get("camera")
    if known:
        fx, fy, cx, cy = known
        reader.camera_params = ",".join(str(v) for v in [fx, fy, cx, cy, 0, 0, 0, 0])
    elif job["primary"][0].get("focal"):
        # The copies COLMAP reads carry no EXIF: the lens's focal length is a start for it.
        f = job["primary"][0]["focal"]
        w, h = job["primary"][0]["size"]
        reader.camera_params = ",".join(str(v) for v in [f, f, w / 2, h / 2, 0, 0, 0, 0])
    extraction = pycolmap.FeatureExtractionOptions()
    extraction.sift.max_num_features = int(job.get("features", 8192))
    extraction.max_image_size = MAX_IMAGE_SIZE
    extraction.num_threads = sift_threads(job)
    pycolmap.extract_features(
        db_path,
        folder,
        image_names=names,
        camera_mode=pycolmap.CameraMode.SINGLE,
        reader_options=reader,
        extraction_options=extraction,
        device=pycolmap.Device.cpu,
    )


def write_priors(db_path: Path, job: dict) -> np.ndarray:
    by_name = {p["name"]: p["prior"] for p in job["primary"]}
    priors = []
    with pycolmap.Database.open(db_path) as db:
        # COLMAP keeps what it read from the files' EXIF; the job's positions replace it.
        db.clear_pose_priors()
        for image in db.read_all_images():
            prior = by_name.get(image.name)
            if prior is None:
                continue
            pp = pycolmap.PosePrior()
            pp.corr_data_id = image.data_id
            pp.position = np.asarray(prior, dtype=float)
            pp.position_covariance = np.diag([4.0, 4.0, 9.0])
            pp.coordinate_system = pycolmap.PosePriorCoordinateSystem.CARTESIAN
            db.write_pose_prior(pp)
            priors.append(prior)
    return np.asarray(priors, dtype=float)


def match(db_path: Path, priors: np.ndarray, job: dict) -> None:
    pairing = pycolmap.SpatialPairingOptions()
    pairing.ignore_z = True
    pairing.max_num_neighbors = int(job.get("neighbors", 20))
    # Photographs farther apart than a few captures do not overlap.
    pairing.max_distance = max(5.0 * spacing(priors), 1.0)
    matching = pycolmap.FeatureMatchingOptions()
    matching.num_threads = threads(job)
    pycolmap.match_spatial(
        db_path,
        matching_options=matching,
        pairing_options=pairing,
        device=pycolmap.Device.cpu,
    )


def reconstruct(db_path: Path, folder: Path, out: Path, job: dict):
    options = pycolmap.IncrementalPipelineOptions()
    options.use_prior_position = True
    options.num_threads = threads(job)
    options.multiple_models = False
    if job["primary"][0].get("camera"):
        # The camera's own calibration is kept: over a flat field the focal length and the
        # height above it cannot be told apart. The lens's distortion is still fitted.
        options.ba_refine_focal_length = False
        options.ba_refine_principal_point = False
    models = pycolmap.incremental_mapping(db_path, folder, out, options)
    if not models:
        fail(
            "COLMAP could not align the photographs: too few of them overlap",
            "fly with more overlap between photographs (75% forward and 70% to the side), "
            "or align on another band (`band`)",
        )
    return max(models.values(), key=lambda r: r.num_reg_images())


def to_priors(rec, job: dict) -> None:
    """Puts the reconstruction in the frame of the GPS priors (a similarity transform)."""
    by_name = {p["name"]: p["prior"] for p in job["primary"]}
    src, tgt = [], []
    for image in rec.images.values():
        if image.has_pose and image.name in by_name:
            src.append(image.projection_center())
            tgt.append(by_name[image.name])
    if len(src) < 3:
        fail(
            "too few photographs were aligned to place the result on the ground",
            "check the photographs carry their GPS position",
        )
    src, tgt = np.asarray(src), np.asarray(tgt)
    ransac = pycolmap.RANSACOptions()
    ransac.max_error = max(3.0, 3.0 * float(np.median(np.abs(tgt - tgt.mean(0)))) * 0.05)
    sim = pycolmap.estimate_sim3d_robust(src, tgt, ransac)
    if sim is None:
        fail(
            "the aligned photographs do not agree with their GPS positions",
            "check the photographs are of one flight",
        )
    tgt_from_src = sim["tgt_from_src"] if isinstance(sim, dict) else sim
    rec.transform(tgt_from_src)


def gradient(a: np.ndarray) -> np.ndarray:
    """The size of the image's gradient after a light blur: what several bands share. The image
    is extended by its edge before blurring, and the outermost pixels are left at zero, so that
    the photograph's frame is no edge to line up."""
    a = a.astype(np.float64)
    k = np.array([1, 4, 6, 4, 1], dtype=np.float64) / 16
    a = np.pad(a, 2, mode="edge")
    a = np.apply_along_axis(lambda r: np.convolve(r, k, mode="valid"), 1, a)
    a = np.apply_along_axis(lambda c: np.convolve(c, k, mode="valid"), 0, a)
    gy, gx = np.gradient(a)
    g = np.hypot(gx, gy)
    g[:3, :] = g[-3:, :] = 0
    g[:, :3] = g[:, -3:] = 0
    return (g - g.mean()) / (g.std() + 1e-12)


def shrink(a: np.ndarray) -> np.ndarray:
    h, w = (a.shape[0] // 2) * 2, (a.shape[1] // 2) * 2
    a = a[:h, :w]
    return 0.25 * (a[0::2, 0::2] + a[1::2, 0::2] + a[0::2, 1::2] + a[1::2, 1::2])


def bilinear(a: np.ndarray, x: np.ndarray, y: np.ndarray) -> np.ndarray:
    h, w = a.shape
    x0 = np.floor(x).astype(int)
    y0 = np.floor(y).astype(int)
    fx, fy = x - x0, y - y0
    ok = (x0 >= 0) & (y0 >= 0) & (x0 < w - 1) & (y0 < h - 1)
    x0c, y0c = np.clip(x0, 0, w - 2), np.clip(y0, 0, h - 2)
    v = (
        a[y0c, x0c] * (1 - fx) * (1 - fy)
        + a[y0c, x0c + 1] * fx * (1 - fy)
        + a[y0c + 1, x0c] * (1 - fx) * fy
        + a[y0c + 1, x0c + 1] * fx * fy
    )
    return np.where(ok, v, np.nan)


# The parameters (h00, h01, h02, h10, h11, h12, h20, h21) each motion fits.
TRANSLATION = [2, 5]
AFFINE = [0, 1, 2, 3, 4, 5]
HOMOGRAPHY = [0, 1, 2, 3, 4, 5, 6, 7]


def ecc(
    template: np.ndarray,
    moving: np.ndarray,
    h0: np.ndarray,
    iterations: int = 60,
    free: list[int] = HOMOGRAPHY,
):
    """Maximizes the correlation of `moving` warped by a homography with `template`
    (Evangelidis and Psarakis, 2008), by Gauss-Newton on the 8 parameters. Returns the matrix
    taking a pixel of `template` to `moving` and the correlation reached: the best of the steps
    taken (Gauss-Newton may overshoot on a repeating pattern such as crop rows). Only the
    parameters in `free` move."""
    hgt, wid = template.shape
    m = max(4, min(hgt, wid) // 20)
    ys, xs = np.mgrid[m : hgt - m, m : wid - m].astype(np.float64)
    xs, ys = xs.ravel(), ys.ravel()
    t = template[m : hgt - m, m : wid - m].ravel()
    gy, gx = np.gradient(moving)
    p = h0.astype(np.float64).copy() / h0[2, 2]
    best = (p.copy(), -1.0)
    worse = 0
    for _ in range(iterations):
        den = p[2, 0] * xs + p[2, 1] * ys + 1.0
        u = (p[0, 0] * xs + p[0, 1] * ys + p[0, 2]) / den
        v = (p[1, 0] * xs + p[1, 1] * ys + p[1, 2]) / den
        w = bilinear(moving, u, v)
        ok = np.isfinite(w)
        if ok.sum() < 0.2 * len(w):
            break
        wx, wy = bilinear(gx, u, v)[ok], bilinear(gy, u, v)[ok]
        x, y, d, uo, vo = xs[ok], ys[ok], den[ok], u[ok], v[ok]
        # d(u, v)/d(h00, h01, h02, h10, h11, h12, h20, h21)
        jac = np.stack(
            [
                wx * x / d,
                wx * y / d,
                wx / d,
                wy * x / d,
                wy * y / d,
                wy / d,
                -(wx * uo + wy * vo) * x / d,
                -(wx * uo + wy * vo) * y / d,
            ],
            axis=1,
        )[:, free]
        tz = t[ok] - t[ok].mean()
        wz = w[ok] - w[ok].mean()
        tn, wn = np.linalg.norm(tz), np.linalg.norm(wz)
        if tn == 0 or wn == 0:
            break
        rho = float(tz @ wz / (tn * wn))
        if rho > best[1]:
            best = (p.copy(), rho)
            worse = 0
        else:
            worse += 1
            if worse >= 3:
                break
        jz = jac - jac.mean(0)
        hess = jz.T @ jz
        try:
            hinv = np.linalg.inv(hess)
        except np.linalg.LinAlgError:
            break
        proj_t = jz.T @ tz
        proj_w = jz.T @ wz
        num = wn**2 - proj_w @ hinv @ proj_w
        den2 = tz @ wz - proj_t @ hinv @ proj_w
        if den2 <= 0:
            break
        lam = num / den2
        err = lam * tz - wz
        dp = hinv @ (jz.T @ err)
        p.flat[free] += dp
        if np.abs(dp).max() < 1e-6:
            break
    return best


def correlation(template: np.ndarray, moving: np.ndarray, h: np.ndarray) -> float:
    """The correlation of `moving` warped by `h` with `template`."""
    _, rho = ecc(template, moving, h, iterations=1)
    return rho


def register(primary: np.ndarray, band: np.ndarray, h0: np.ndarray) -> tuple[np.ndarray, float]:
    """The homography taking a pixel of `primary` to `band`, coarse to fine from `h0`, or `h0`
    itself (the camera's calibration) when refining it does not line the bands up better."""
    levels = 0
    a, b = gradient(primary), gradient(band)
    pyramid = [(a, b)]
    while min(pyramid[-1][0].shape) > 200 and levels < 4:
        pyramid.append((shrink(pyramid[-1][0]), shrink(pyramid[-1][1])))
        levels += 1
    # A pixel (x, y) of a level is (2x + 0.5, 2y + 0.5) of the level below.
    up = np.array([[2.0, 0.0, 0.5], [0.0, 2.0, 0.5], [0.0, 0.0, 1.0]])
    down = np.linalg.inv(up)
    h = h0.astype(np.float64)
    for _ in range(levels):
        h = down @ h @ up
    # A shift on the coarse levels, then the rest of the motion on the photograph itself: fitting
    # all of it on a few coarse pixels of parallel rows runs away along the rows.
    for level in range(levels, -1, -1):
        ta, tb = pyramid[level]
        h, _ = ecc(ta, tb, h, iterations=40, free=TRANSLATION)
        if level:
            h = up @ h @ down
    h, _ = ecc(a, b, h, iterations=30, free=AFFINE)
    h, _ = ecc(a, b, h, iterations=20, free=HOMOGRAPHY)
    rho = correlation(a, b, h)
    start = correlation(a, b, h0)
    if start >= rho:
        return h0 / h0[2, 2], start
    return h / h[2, 2], rho


def read(folder: Path, name: str) -> np.ndarray:
    bitmap = pycolmap.Bitmap.read(str(folder / name), False)
    a = np.asarray(bitmap.to_array(), dtype=np.float64)
    if a.ndim == 3:
        a = a.mean(axis=2)
    return a


def homographies(folder: Path, job: dict) -> dict:
    """For each other band, the homography from the aligned band, the best of a few captures
    spread through the flight (the cameras are fixed to each other; parallax at flying height is
    a fraction of a pixel)."""
    out = {}
    for band, pairs in job.get("bands", {}).items():
        if not pairs:
            continue
        step = max(1, len(pairs) // 6)
        best = (None, -2.0)
        for pair in pairs[::step][:6]:
            h0 = np.asarray(pair.get("init") or np.eye(3).ravel(), dtype=float).reshape(3, 3)
            try:
                h, rho = register(read(folder, pair["primary"]), read(folder, pair["name"]), h0)
            except Exception as e:  # noqa: BLE001 - one capture failing does not stop the band
                log(f"band {band}: {pair['name']}: {e}")
                continue
            log(f"band {band}: {pair['name']}: correlation {rho:.3f}")
            if rho > best[1]:
                best = (h, rho)
        if best[0] is None or best[1] < 0.2:
            fail(
                f"the `{band}` band does not line up with the aligned band",
                "align on another band (`band`), or leave this band out of the photographs",
            )
        out[band] = [float(v) for v in best[0].ravel()]
    return out


def solution(rec) -> dict:
    cameras = {
        str(cid): {
            "model": cam.model.name,
            "width": cam.width,
            "height": cam.height,
            "params": [float(v) for v in cam.params],
        }
        for cid, cam in rec.cameras.items()
    }
    images = {}
    for image in rec.images.values():
        if not image.has_pose:
            continue
        pose = image.cam_from_world()
        rotation = np.asarray(pose.rotation.matrix(), dtype=float)
        images[image.name] = {
            "camera": str(image.camera_id),
            "rotation": [float(v) for v in rotation.ravel()],
            "translation": [float(v) for v in np.asarray(pose.translation).ravel()],
        }
    points = [
        [float(p.xyz[0]), float(p.xyz[1]), float(p.xyz[2]), float(p.error)]
        for p in rec.points3D.values()
        if p.track.length() >= 2 and math.isfinite(p.error)
    ]
    if len(points) > MAX_POINTS:
        keep = np.random.default_rng(0).choice(len(points), MAX_POINTS, replace=False)
        points = [points[i] for i in sorted(keep)]
    return {
        "cameras": cameras,
        "images": images,
        "points": points,
        "error": float(rec.compute_mean_reprojection_error()),
    }


def main() -> None:
    if len(sys.argv) != 3:
        fail("usage: align.py job.json out_dir", "run it from drone/align@1")
    job = json.loads(Path(sys.argv[1]).read_text())
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    folder = Path(job["folder"])
    if len(job["primary"]) < 3:
        fail(
            f"{len(job['primary'])} photographs cannot be aligned",
            "give at least 3 overlapping photographs of the band to align",
        )
    with tempfile.TemporaryDirectory(dir=out) as work:
        work = Path(work)
        db_path = work / "database.db"
        log("finding features")
        extract(db_path, folder, job)
        priors = write_priors(db_path, job)
        log("matching photographs")
        match(db_path, priors, job)
        log("aligning")
        rec = reconstruct(db_path, folder, work / "sparse", job)
        to_priors(rec, job)
        result = solution(rec)
    result["total"] = len(job["primary"])
    result["registered"] = len(result["images"])
    log(f"aligned {result['registered']} of {result['total']} photographs")
    result["homographies"] = homographies(folder, job)
    tmp = out / "solution.json.part"
    tmp.write_text(json.dumps(result))
    tmp.replace(out / "solution.json")


if __name__ == "__main__":
    main()
