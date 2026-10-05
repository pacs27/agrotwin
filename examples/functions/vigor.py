"""An example function with numpy: copy it to ~/.agrotwin/functions to use it in any twin."""

from agrotwin.functions import function


@function("mine/vigor@1", title="Vigor gap", units="1", inputs=2, params=["gain"], whole=False)
def vigor(ndvi, ndre, gain=1.0):
    """How much greener NDVI is than NDRE, times `gain`: high where the canopy is dense but
    its chlorophyll lags, a hint of nitrogen stress."""
    return gain * (ndvi - ndre)
