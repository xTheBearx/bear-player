# Decisions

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
