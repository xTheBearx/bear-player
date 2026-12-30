# Working on Bear Player

Start with the [code map](docs/CODE-MAP.md). Find the task and open its entry
points and nearest tests. See [development](DEVELOPMENT.md) for the toolchain
and [quality checks](docs/QUALITY.md) for the pinned Bear Design rules.

- Inspect the branch, base commit and working tree before editing. Agree on
  the paths each contributor owns, one integrator and an example of any
  shared interface before parallel work. Use separate worktrees and build
  directories when tests rebuild the same executables.
- Keep desktop state changes on the event thread. Send blocking playback
  work to the engine. Test cancellation, late results and exit as well as
  normal playback. Keep the wire format and worker tests together.
- For decoder work, keep bit consumption and reference updates in order.
  Add a reproducible comparison, including a boundary case. Edit calibration
  scripts at the source and [verify their outputs](docs/WMA-TABLES.md).
- Run the focused tests, then have the integrator run
  `python3 tests/local.py` on the combined work. Record the commit, scope,
  changed behaviour, results and any skipped platform checks. Check that the
  base has not moved before publishing.
- Give every source file an opening description. Keep the task table current,
  run `python3 tools/code_map.py --write` after merging and inspect its diff.
  Never refresh a quality baseline to make a failing check pass.
