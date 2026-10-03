"""Operations of whole fields: management zones and the N balance (README case 11.3)."""

from __future__ import annotations

from .twin import Layer


def management_zones(*layers: Layer, n: int = 3, name: str | None = None) -> Layer:
    """`n` management zones (labels 1 to `n`, 1 where the layers are lowest) by k-means over
    layers on one grid, each standardized first. Pixels missing a layer have no zone."""
    if not layers:
        raise ValueError("management_zones needs at least one layer")
    return layers[0].twin._new("core/management_zones@1", list(layers), name, n=n)


def n_balance(
    target_yield: Layer,
    soil_n: Layer,
    uptake: float,
    efficiency: float,
    name: str | None = None,
) -> Layer:
    """The nitrogen dose of a balance, as a rule: `(uptake * target_yield - soil_n) / efficiency`,
    never below 0. `uptake` is the N the crop takes per unit of yield (0.025 is 25 kg of N per
    t), `efficiency` the share of the applied N the crop uses (0.7). The dose is in the units of
    `soil_n`, which must be those of `uptake * target_yield`."""
    need = (uptake * target_yield - soil_n) / efficiency
    dose = need.clip(min=0)
    return dose.named(name) if name else dose
