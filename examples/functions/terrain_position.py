"""An example function with GDAL: copy it to ~/.agrotwin/functions to use it in any twin.

Needs GDAL's Python bindings where the twin runs, matching the system GDAL:
    uv pip install --python bindings/python/.venv/bin/python "gdal==$(gdal-config --version)"
"""

from agrotwin.functions import function


@function("mine/terrain_position@1", title="Hollows and ridges", units="m")
def terrain_position(dem, grid):
    """Topographic Position Index from GDAL (`gdaldem TPI`): how much higher each pixel is than
    the eight around it. Below zero are hollows where water and cold air gather, above zero ridges."""
    from osgeo import gdal

    tpi = gdal.DEMProcessing("", grid.dataset(dem), "TPI", format="MEM", computeEdges=True)
    return tpi.GetRasterBand(1).ReadAsArray()
