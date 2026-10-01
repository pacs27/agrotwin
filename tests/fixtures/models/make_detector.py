"""Builds `plant-detector.onnx`, a model that "detects" bright green pixels, for tests.

    uv run --with onnx python tests/fixtures/models/make_detector.py

Input `image` is `[1, 3, H, W]`. A pixel whose green band is above 0.5 is a plant; each becomes a
3x3 box around it, `[x1, y1, x2, y2, score, class]`, so the output is `[plants, 6]`.
"""

from pathlib import Path

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper


def const(name, value):
    return numpy_helper.from_array(np.array(value), name)


nodes = [
    helper.make_node("Gather", ["image", "one"], ["green"], axis=1),  # [1,1,H,W]
    helper.make_node("Greater", ["green", "half"], ["bright"]),
    helper.make_node("NonZero", ["bright"], ["idx"]),  # [4, M]: batch, channel, y, x
    helper.make_node("Gather", ["idx", "yx"], ["yx_int"], axis=0),  # [2, M]
    helper.make_node("Cast", ["yx_int"], ["yx_f"], to=TensorProto.FLOAT),
    helper.make_node("Transpose", ["yx_f"], ["yx_t"], perm=[1, 0]),  # [M, 2] as (y, x)
    helper.make_node("Gather", ["yx_t", "xy"], ["xy_t"], axis=1),  # [M, 2] as (x, y)
    helper.make_node("Sub", ["xy_t", "one_f"], ["lo"]),
    helper.make_node("Add", ["xy_t", "two_f"], ["hi"]),
    helper.make_node("Gather", ["xy_t", "zero"], ["first"], axis=1),  # [M, 1]
    helper.make_node("Mul", ["first", "zero_f"], ["zeros"]),
    helper.make_node("Add", ["zeros", "one_f"], ["score"]),
    helper.make_node("Concat", ["lo", "hi", "score", "zeros"], ["boxes"], axis=1),
]
graph = helper.make_graph(
    nodes,
    "plants",
    [helper.make_tensor_value_info("image", TensorProto.FLOAT, [1, 3, None, None])],
    [helper.make_tensor_value_info("boxes", TensorProto.FLOAT, [None, 6])],
    [
        const("one", np.array([1], dtype=np.int64)),
        const("zero", np.array([0], dtype=np.int64)),
        const("yx", np.array([2, 3], dtype=np.int64)),
        const("xy", np.array([1, 0], dtype=np.int64)),
        const("half", np.array(0.5, dtype=np.float32)),
        const("one_f", np.array(1.0, dtype=np.float32)),
        const("two_f", np.array(2.0, dtype=np.float32)),
        const("zero_f", np.array(0.0, dtype=np.float32)),
    ],
)
model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 13)])
model.ir_version = 8
onnx.checker.check_model(model)
onnx.save(model, Path(__file__).with_name("plant-detector.onnx"))
