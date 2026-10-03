"""What time it is for a twin that runs by itself (`Twin.run(every=...)`).

A clock says the time as ISO 8601 text and waits until a later one. `Clock` is the computer's;
`TestClock` jumps instead of waiting, so a test runs a week of a twin in no time. The engine
works out when the next tick is (`next_time`); a clock only tells the time and waits.
"""

from __future__ import annotations

import time
from datetime import UTC, datetime


class Clock:
    """The computer's clock, in UTC."""

    def now(self) -> str:
        return datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")

    def sleep_until(self, when: str) -> None:
        target = datetime.fromisoformat(when)
        time.sleep(max(0.0, (target - datetime.now(UTC)).total_seconds()))


class TestClock(Clock):
    """A clock that starts at `start` and moves only when told: `sleep_until` jumps there."""

    __test__ = False  # not a pytest test class

    def __init__(self, start: str):
        self._now = start

    def now(self) -> str:
        return self._now

    def sleep_until(self, when: str) -> None:
        self._now = when
