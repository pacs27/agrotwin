"""In-process agrotwin plugins: connectors (`sentinel2`, `aemet`, tables) and the water balance."""

from . import aemet, sentinel2, series, water_balance

__all__ = ["aemet", "sentinel2", "series", "water_balance"]
