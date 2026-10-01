"""Connectors as in-process agrotwin plugins: `register(plugins, ...)` adds their ops."""

from . import aemet, sentinel2

__all__ = ["aemet", "sentinel2"]
