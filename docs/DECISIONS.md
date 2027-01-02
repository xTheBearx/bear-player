# Decisions

## 2027-01-01 · Signed release publication

A protected version tag starts the build. The final installer bytes must
pass installation, upgrade and removal checks on each native platform.
Each job records the tested commit and hash. Keep the signing environment
separate from the jobs that run previous installers or write to GitHub.
Verify the complete draft before making it public so the stable updater
always sees a matching signed list, checksums and downloads. Release
candidates remain excluded from stable updates.

Bear Player 0.6.8 uses the shared certificate. A one-time manual upgrade
keeps the previous version's key check intact. The UI computes the displayed
fingerprint from the same bundled certificate as the update verifier.
Opening release notes never takes over an installer's confirmation channel.

## 2026-12-31 · Decoder changes

Check source using the upstream parser and no baselines. Apply the
approved 100-column width only to Rust. The other source languages
retain the preferred 80 columns. Report the unadjusted upstream
measurements separately when comparing with another Bear project.

Keep packet, prediction and reconstruction state with the decoder.
Move syntax reads into helpers at bitstream boundaries. Regression tests
must check the next bit or frame as well as the value just produced.
The same input must give the same pixels and PCM as the pre-change build
unless a documented bug fix changes its result.

The executable supplies the worker entry point. The isolation module
prepares the process and restrictions without importing the engine.
The live network source boxes its media to avoid reserving space for
a full decoder in every network result.

Keep candidate tags separate from stable updates. A release candidate
can upgrade to the final release of the same version. Stable players
ignore candidates. See [release verification](RELEASE.md).

## 2026-12-31 · Verification

The full local suite checks the raw Bear Design and Clippy results.
This supersedes the adoption gate of 2026-12-30. Source and lint
allowances have been removed. The functional references in
[data/baselines](../data/baselines/) still protect expected media output.
An unavailable mandatory check leaves
verification incomplete. See [quality checks](QUALITY.md).

## 2026-12-31 · Desktop ownership

SDL event handling owns visible player state. Storage and update workers
return results for the event thread to apply. A newer request can make a
read obsolete. An accepted write must finish or report a failure.
Read errors protect existing settings and history against replacement.
Each queue owns its own undo history. A save decision precedes replacement.

Use the embedded [guide](HELP.md) for visible commands and shortcuts.
Search and keyboard focus remain scoped to the active editor. AccessKit
projects the desktop control tree into native accessibility APIs.
Test the platform adapter independently of the headless model.

## 2026-12-31 · Layout selection and command search

Split, Cinema and Compact change how the current media and queue are
shown. Keep three visible options and one Tab stop. This follows the
[option group rule][options]. The player uses the 12 px control style in
its 25 px strip. The 15 px semibold view title belongs in a separate
navigation bar. Center the whole icon and label, with both aligned to
the controls on the same strip. Check keyboard focus after Ctrl+1,
Ctrl+2 and Ctrl+3 even before the next repaint.

Put [command search][search] in View. The four standard Help entries
keep their positions. Ctrl+K opens the same dialog from playback and
the Help tab. The menu owns each action, its name and its shortcut.
Check live availability before dispatch. Exclude transient file names,
devices and confirmation actions from the command index.

[options]: https://github.com/xTheBearx/bear-design/blob/c340a82e636e1f3bfcb60b81fcb2c5e5cbe9c564/DESIGN.md#63-options-and-toggles
[search]: https://github.com/xTheBearx/bear-design/blob/c340a82e636e1f3bfcb60b81fcb2c5e5cbe9c564/DESIGN.md#610-command-search

## 2026-12-31 · Visual identity

Bear Design assigned the white mark on a rounded orange ground to
Bear Player at revision `45834831`. Preserve alpha through PNG, ICO
and SDL so the corners show the desktop underneath. The interface keeps the standard blue accent.
Bundle typefaces with their notices to make text measurements repeatable.
Use the dark SDL capture in the README so the example reflects the renderer.

## 2026-12-31 · Distribution

Use Cargo metadata for release and installer versions. This supersedes
the independent Windows version fallback. Gate release assets on the
checksum manifest and signed installer list. Keep portable updates manual.
See the [release checklist](RELEASE.md).

## 2027-01-01 · Shared Windows publisher

Use Bear Torrent’s public DER certificate for Windows signing and for the
updater on both platforms. Keep the download name `Bear-Player.cer`.
A single pin in the source tree lets both the release tools and the player
verify the same identity. Restrict access to the corresponding PFX in each
repository’s `release` environment. An older player cannot verify a new key,
so the [first upgrade](../README.md#installation-and-updates) is manual.

## 2027-01-01 · Video presentation and decoder ownership

Use the existing display timeline and the audio device clock to schedule
video. Keep SDL state changes on its event thread. Start bounded work
on the second picture inside the decoder, preserving the isolation policy
and message format. Borrow picture bytes only for a synchronous write.
The in-process queue continues to own its pictures. See
[playback performance](PLAYBACK-PERFORMANCE.md) for the checks.

## 2027-01-01 · Redraws and optional picture data

Keep event polling, transport, background jobs and accessibility independent
of the repaint decision. Cache labels per renderer with explicit limits.
Use the existing validated planar format for eligible software downscaling.
The worker stays isolated. The optional inspection request travels with
the color request. Reopening inspection replaces the queue and redecodes
the current picture when needed, including while paused. Library movie
readers continue to supply inspection data by default. Require the
[redraw checks](PLAYBACK-PERFORMANCE.md#pre-release-redraw-checks) before
creating a release tag.

## 2027-01-01 · Retained controls and reusable pictures

Keep the SDL event thread responsible for the window, including partial
software updates and input that interrupts a timed wait. Retain controls
only while they stay outside the film and no invalidation is pending.
Keep paused audio ready briefly and open output only on demand.

Use one bounded, owned spare per isolated movie. The receiver can refill it
only after the old frame leaves the display. Keep all worker input checks
and the same wire format. No writable memory crosses the process boundary.
Keep scalar codec fallbacks and compare optimized output with the prior
build. See [playback performance](PLAYBACK-PERFORMANCE.md).

## 2027-01-02 · Idle wakeups and job completion

Let SDL block indefinitely when there is no deadline. Keep queued results
on their own channels. Signal after publication or disconnection, clear
the wake flag before draining and invalidate the display only for visible
changes. Preserve the first input event returned by the wait. Keep timed
playback and device deadlines separate from redraw decisions.

Use cancellable native folder notifications with a worker retry when
the watch is unavailable. Keep OS callbacks off the rendering path.
Check [quiet windows](PLAYBACK-PERFORMANCE.md#pre-release-redraw-checks)
for zero redundant draws and verify recovery from real input.
