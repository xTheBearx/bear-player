"""Windows Media fixture generation, replay and comparator self-tests."""

from .checks import self_test
from .compare import coverage, invoke
from .fixtures import (
    CASES,
    DEFAULT_CASES,
    FixtureRun,
    capture_fixture,
    inventory,
    run_cases,
)

__all__ = [
    "CASES",
    "DEFAULT_CASES",
    "FixtureRun",
    "capture_fixture",
    "coverage",
    "inventory",
    "invoke",
    "run_cases",
    "self_test",
]
