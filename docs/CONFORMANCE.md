# Bear Design review · 2026-12-31

This change started at [95502a1](https://github.com/xTheBearx/bear-player/commit/95502a1a36c48ebf1f759eabd48100f8cba4b617).
The [strict gate](QUALITY.md) remains open. This record distinguishes
what changed from the evidence needed to sign it off. Every outstanding
finding still counts. The [original adoption measurements](MEASUREMENTS.md)
describe a different revision.

## Compliance branch verification

The compliance branch uses the project limit of 100 columns for
Rust and 80 for other languages. The Bear Design checker scanned 1,082
files with no required findings, recommendations, advisories or baseline
matches. Repeated lines accounted for 1.714% of the source. See
[quality checks](QUALITY.md) for reproduction and [module
dependencies](MODULES.md) for the separate Rust graph findings.

| Check on Linux x86-64 | Result |
|---|---|
| Clippy 0.1.101 on all targets | Zero diagnostics |
| Python | 166 passed, including coverage and workload checks |
| Rust debug and release | 1,057 passed and 31 ignored in each build, including two passing documentation examples. |
| Desktop | 305 regular tests passed. All seven worker tests passed separately in debug and release builds. |
| Formatting, code map, Rustdoc, notices and icons | Passed |
| Windows x64 | MinGW built the GUI executable and checked the test targets |
| Linux ARM64 | The library cross-check passed |
| Repair | 100 of 100 passed with OpenH264 and Kvazaar available |
| Decoder comparison | 128 matches across 32 encodes |
| Menu stress with dummy drivers | Eight runs with 100 extra focus changes per run passed |
| Display with dummy drivers | All 18 combinations of resolution and frame rate passed |

The [current desktop build][desktop] includes the selector and command
search fixes. A fresh SDL capture matched the published documentation
image byte for byte. Windows test targets compiled and the linked
executable uses the GUI subsystem. Windows execution is still open.

[desktop]: https://github.com/xTheBearx/bear-player/commit/a8b30a29f06ff431dd0993cc34986409d698ce41

The [first integrated Rust build][verified] and the earlier
[media checkpoint][media] both passed all 100 repair cases.
The comparison with the previous player checks the original encode,
the header alone, a truncated file and a damaged file. Results include
rejections, metadata, pixel bytes and audio samples. Cargo starts a
nested profile test. The totals count the parent test only once.

Split, Cinema and Compact now form one option group. The [updated
capture](images/player-dark.png) shows the same 12 px body text as Queue
and Details. The tests check the combined width of each icon and label,
the text baseline and the selected indicator at different widths.
All seven zoom settings have boundary tests. A dummy SDL playback test
switches from Split to Cinema using Ctrl+2, checks Enter and Space
before repaint, moves to Compact with Right and tabs to Details.
At the [focus checkpoint][focus], all 18 focused tests passed. In a
separate checkout, restoring the old pointer coordinate calculation
and removing the focus updates made both pixel tests and the SDL
playback test fail. Ctrl+2 left the keyboard on the previous layout.
A click at a drawn edge missed the control at fractional zoom.

The Preferences test draws the controls, sends SDL button events and
checks the open section and focused setting. Restoring the old command
handler closed Preferences on the first click on Interface size. The
fixed handler keeps the dialog open. Tab and Shift+Tab discard an
unconfirmed list highlight when leaving a field. The caption tests cover
both Shift keys, two to four font choices, a five-choice dropdown,
scrollbar movement, full font labels and accessible selection. All 27
focused tests passed. Screen readers still need native verification.

The December 31 [guide update][guide] adds command search and refines
list selection, dialog scrolling and Help. Ctrl+K is available under
View, keeping the four Help commands in order. The search uses menu
names and shortcuts. It ignores disabled results and rechecks the chosen
command when the list changes. The SDL tests use both keyboard input
and the right edge of a row. They also verify that Escape takes the
reader back to the same Help topic. AccessKit tests check the focused
field, highlighted result and topic selection. Before the focus fix,
asking for the second topic left the first one selected.

At 300% text zoom, tests check that Help wraps its title and article
and keeps the last line visible. Other tests scroll through a batch of
10,000 filenames without moving the dialog buttons or starting repairs.

[guide]: https://github.com/xTheBearx/bear-design/blob/c340a82e636e1f3bfcb60b81fcb2c5e5cbe9c564/DESIGN.md#610-command-search

The first [instrumented media run][media] timed out while reconstructing a
damaged MP4 without a reference. The release build passed this case.
With three threads per instrumented process all six original coverage repair
cases passed, including that MP4 in 159.3 seconds. The coverage driver
now defaults to three threads for this workload. It respects an explicit
thread count. The regular repair tests and the deadline are unchanged.

A staged LLVM run against [main at e65810e][base] measured the
[current desktop build][desktop]. Overall coverage reached 122,572 of
142,444 mapped lines (86.05%). Coverage of changed lines reached 74,435
of 85,897 (86.66%). The targets are 80% and 85%. Forty files had no
host mapping, including Windows implementations and data tables.

The desktop tests, worker, display, menu stress and loopback workloads
ran again after the last changes. The unchanged library and media
workloads used matching executable hashes from the [previous desktop
revision][prior]. All 353 survey comparisons and 284 VC-1 encodes
finished in one run. All four partial-playback and 15 repair cases
passed. The instrumented MP4 recovery had previously timed out under
load. It now runs after the other 14 cases with the same 200-second
limit per attempt.

[prior]: https://github.com/xTheBearx/bear-player/commit/ee6f06bc3a411e36c02e37b78920686fd07f6a5e

An earlier run at the [media checkpoint][media] against `e65810e` covered
118,212 of 138,519 mapped lines overall (85.34%) and 66,326 of 77,276
changed lines (85.83%). This included all 353 survey comparisons,
284 VC-1 encodes, four partial playback comparisons, four loopback
streams and 15 repair cases. After a session interruption, the last
156 survey cases resumed with the same executable. The combined case
list matched the registry, including duplicates. The [coverage
tool](COVERAGE.md) now exports each build separately. This removes an
LLVM warning about eight mismatched functions without changing the
measured counts for the original cases.

The v0.6.7-rc.2 prerelease predates these changes. Its installer builds do
not validate this branch. The [native matrix](#native-verification-matrix)
still requires physical desktop, accessibility and installer checks.

[verified]: https://github.com/xTheBearx/bear-player/commit/78012810e44fcd6680a153249fa245b560d5561c
[focus]: https://github.com/xTheBearx/bear-player/commit/125d58b748075dff83f4ce049a4ee88321646a99
[media]: https://github.com/xTheBearx/bear-player/commit/e53756fc505accf955e6f7753bdda19140a4a8f0

## Initial design branch verification

The [combined branch][tested] includes [the upstream license update][base].
The tests below ran on Linux x86-64 with Rust 1.93.0, using SDL dummy
drivers for window and audio tests. The suite was run in stages. After
fixes, the affected tests were repeated. This is an incomplete gate.

### Strict checks

The unmodified Bear Design checker scanned 674 files. It matched zero
allowances. Duplicate lines accounted for 2.520% of the scanned lines.
Each row counts occurrences. One function can have several findings.

| Finding | Initial review | Combined branch |
|---|---:|---:|
| Required | 369 | 338 |
| Recommended | 9,397 | 9,025 |
| Advisory | 23 | 17 |
| Total | 9,789 | 9,380 |

| Open category | Required | Recommended |
|---|---:|---:|
| Complexity | 183 | 594 |
| Function length | 109 | 1,169 |
| Parameters | 24 | 324 |
| Nesting | 22 | 366 |
| Line length | 0 | 6,406 |
| File length | 0 | 114 |
| Class or equivalent block | 0 | 52 |

Seventeen large files also triggered review advisories. Clippy 0.1.101
reported 144 blocking diagnostics. The counts include both old code and
moved functions. The published source and lint checks accept no allowances.
Use the [reproduction commands](QUALITY.md) for current file and line numbers.

### Regression results

| Check | Local result |
|---|---|
| Python | 76 passed, including the installed guide and missing-case regressions |
| Rust debug | 622 passed, 31 ignored |
| Rust release | 624 passed, including two documentation examples, 31 ignored |
| Formatting, map, license notices, generated icons and Rustdoc | Passed |
| Focus and menu stress | All eight seeds passed. All eight also passed with 100 extra focus changes per seed. |
| Isolated playback | Seven dedicated worker tests passed |
| Compatibility | All 353 registered encodes played correctly. All 111 lossless files matched. |
| Before and after decoder comparison | 64 identical results across 16 inputs and four conditions |
| Audio | Zero differences on three comparisons of 71,972 frames each |
| Recovery | 96 of 100 repair cases passed. Four were unavailable, which fails the gate. All 13 depth, two packet and 14 options tests passed. |
| Damaged input | 3,000 inputs with zero reported faults |
| Playback integrations | Partial files, playback matrix, synchronization, network, 30 quick starts, 16 interruption scenarios and independent codec comparisons passed |
| Builds | Windows x64 cross-build, Linux ARM64 library check and local Debian x64 package extraction passed |

The full run exposed an unexpected platform command, lost playback
control after clicking a slider, and a stress driver that could wait
at the unsaved queue prompt. The command now goes through the platform
helper. The transport accepts Space after a slider click. The test
driver uses the visible confirmation only for its temporary queue
during replacement or shutdown. Unexpected exits and timeouts still fail.

### Missing evidence

[LLVM coverage][coverage] on the [player code][measured] against
[the updated base][base] reached 81,028 of 121,613 mapped lines
(66.63% overall) and 8,836 of 13,127 added lines (67.31% changed).
The targets are 80% and 85%. The subsequent Rust changes are confined
to the focus test driver and test-only inspection of the quit prompt.
These measurements cover the library and desktop test binaries only.

[coverage]: COVERAGE.md
[measured]: https://github.com/xTheBearx/bear-player/commit/68ce6741e1b643abb32b7a275893cd7b61669924

FFmpeg lacked the OpenH264 and Kvazaar encoders in this run. All four
cases passed at the later media checkpoint. The private D-Bus socket was denied. Docker was
unavailable for the old Linux package and distribution checks, and Wine
was unavailable for the two Windows execution checks. The [native
matrix](#native-verification-matrix) is still open.

[base]: https://github.com/xTheBearx/bear-player/commit/e65810e224668f6087e4526c1389e9e33aa2f15d
[tested]: https://github.com/xTheBearx/bear-player/commit/0b6922c77edb4e4def82b9652a831e83ce1091cc

## Recovery and data integrity

| ID | Change | Verification |
|---|---|---|
| 01 | Parse history into temporary state and preserve a failed read. | Invalid entries, old lists and write protection |
| 02 | Recognize missing settings separately from unreadable ones. | Invalid encoding, incomplete profiles and startup writes |
| 03 | Give the active editor first refusal of input. | Delete and shortcuts over a modal window, focus loss and return |
| 04 | Track the cursor and selection in text fields. | Scaled clicks, UTF-8 boundaries and clipboard operations |
| 05 | Separate download, verification and explicit installer launch. | Cancel active operations and reject obsolete replies |
| 06 | Queue profile writes, folder discovery and saved-list work. | Slow writes, coalescing, cancellation and stale reads. Large network folders still need interactive timing. |
| 07 | Retain per-tab undo, redo and closed tabs. Confirm unsaved work. | Cancelled saves, duplicate paths, identical tabs and obsolete save replies |
| 08 | Classify restart decisions separately from user messages. | Check retry limits and failures with similar text. Some operations still return strings. |

## Input, access and Help

| ID | Change | Verification |
|---|---|---|
| 09 | Route keyboard focus through the active surface with a visible focus indicator. | Forward and reverse traversal, hidden controls and filtered choices |
| 10 | Publish AccessKit controls, states and actions. | Tree and action tests. Native screen reader validation remains open. |
| 11 | Derive foreground colors from selection and hover. | Palette tests and gallery selection. Inspect high contrast on both desktops. |
| 12 | Connect shortcuts, menu commands and Help to the command catalog. | Check dispatch, aliases and context actions. Search the same menu actions with Ctrl+K. Audit remaining hand-authored labels. |
| 13 | Scope filtering and Escape to the active search or menu. | Search terms, empty results, focus and dismissal |
| 14 | Separate queue selection and playback, with range selection and scrolling. | Modifier keys, filtered lists and scroll bounds |
| 15 | Handle slider steps, pointer input and reset separately from seeking. | Test endpoints, image timing and transport gestures |
| 16 | Keep four ordered Help commands and move statistics and reports to View. | Command order, F1, F3 and About version |
| 17 | Embed searchable [offline Help](HELP.md). | Topic order, search, independent zoom, scrolling and the shortcut list |
| 18 | Write two bounded diagnostic logs with private mode suppression. | Rotation, redaction, unavailable directory and missing file manager |
| 19 | Distinguish installed and portable copies and verify release checksums. | Fixture manifests, signature and package metadata. Fresh signed upgrades remain open. |

## Desktop presentation

| ID | Change | Verification |
|---|---|---|
| 20 | Pin shared palette, sizes and motion values. | Compare bundled values with the external design checkout and test constants. |
| 21 | Bundle Inter and JetBrains Mono NL with notices and filename fitting. | Glyphs, long names, license generation and display scaling |
| 22 | Align menu rows and indicators while retaining side menus. | Test clipping, paging and action targets |
| 23 | Share dialog frame and footer controls. | Check dismissal and focus in compact and full screen modes |
| 24 | Stage Preferences edits in a searchable window. | Apply, Cancel, OK and filtering. Review discoverability of settings outside the four sections. |
| 25 | Use option groups and lists for finite choices. | Test value selection and staged previews |
| 26 | Draw control states and align labels with the hit regions. | Check disabled and selected states with both pointer and keyboard |
| 27 | Delay tooltips and scale rounded icon strokes. | Check timing and weight at more than one scale |
| 28 | Honor system motion and appearance preferences. | Check initial state and user changes on real desktops |
| 29 | Persist placement and panel layout. | Removed displays, narrow layouts and saved width |
| 30 | Show available recents and opening actions and retain version in status. | Check private startup, unknown durations and the last status fact |
| 31 | Show work and temporary outcomes while retaining failure detail. | Expiration, later messages and cancellation. Verify long operations interactively. |

## Code and delivery

| ID | Change | Remaining evidence |
|---|---|---|
| 32 | Pin Bear Design, remove source and lint allowances and enforce raw results. | Recheck the exact merge tree. |
| 33 | Split AC-3 block stages, HEVC shape search, DVD menu decoding and AV1 restoration. | Complexity and nesting passed on the compliance branch. |
| 34 | Group inputs and extract stages for desktop and codec operations. | Function length and parameter counts passed on the compliance branch. |
| 35 | Separate rendering, input, playback, codec indexing, reconstruction and tests. | Review the [completed splits](LARGE-FILES.md) and their call sites. |
| 36 | Shorten changed expressions and preserve generated license text. | The source checkpoint meets the 100-column Rust and 80-column non-Rust limits. |
| 37 | Make arithmetic explicit, separate overlapping cases and use sized groups. | Pinned Clippy passed with zero diagnostics and no baseline. |
| 38 | Document library exports and add executable examples. | Rustdoc passed with missing documentation denied. Two executable examples passed. |
| 39 | Separate desktop event, storage, presentation and update responsibilities. | Review [cyclic module groups](MODULES.md) and controller coupling. |
| 40 | Apply the registered white mark on rounded orange and preserve transparent corners. | Check the installed shortcuts and taskbar at multiple sizes. |
| 41 | Add a dark SDL capture and link the current guide and limits. | Retaken with the centered layout selector. |
| 42 | Move long references and measurements. Add decisions, templates and release fragments. | Review the generated [map](CODE-MAP.md). |
| 43 | Specify checkout rules and verify generated files. | Compare native Windows and Linux worktrees. |
| 44 | Keep changes on topic branches with a documented local gate. | Complete independent review and compare the combined tree before merging. |
| 45 | Derive installer metadata from Cargo and check version, notes and signed artifacts. | Follow [release verification](RELEASE.md) before tagging. |
| 46 | Track survey cases, reject missing tools and [measure coverage](COVERAGE.md). | Both coverage targets passed. Investigate any missing or intermittent cases on each run. |
| 47 | Exercise SDL, the native adapters and installer inputs separately. | Complete the physical matrix below. |

## Native verification matrix

Record OS build, CPU, GPU and driver, audio device, display scale, player
commit and test media for each result. A headless test or cross-build
cannot establish a native pass. All physical rows below remain open.

| Environment | Procedure | Expected behavior |
|---|---|---|
| Windows x64 and Linux x64 | Open and close menus with no dialog, Alt+Tab away for a minute, then return. Repeat with a menu open, paused, playing, seeking, on slow storage and in full screen. | The window responds immediately, no menu action fires, playback state and focus recover. |
| Windows x64 and Linux x64 | Test light, dark, high contrast and reduced motion at 100% and 200%. Move to another display and disconnect it. | The window stays reachable. Controls remain legible, aligned and accessible without animation. |
| Windows x64 | Restart with Light and Dark saved. Switch themes in View, preview and cancel in Preferences, then apply. With Follow system theme selected, change Windows app colors and toggle a contrast theme. | The native title bar matches the applied theme from first show. Previews leave it alone. Windows contrast colors take priority. Focus, position and window buttons stay intact. |
| Narrator or NVDA and Orca | Traverse with the keyboard only. Open a dialog, change a slider, select queue items, search Help and dismiss it. | Announce names, current values, selection, focus and errors. Background actions stay unavailable during a modal operation. |
| Windows x64 | Test protected playback and the explicit D3D11 sharing path. Reset graphics and hotplug audio. | Respect isolation consent and restore playback or report a useful error. |
| Linux x64 and ARM64 | Install the matching package, play and seek media, switch output, exercise MPRIS and close with a long queue. | Correct architecture and associations, responsive controls, no lost edits. |
| Every distribution | Clean install, upgrade, cancel verification, reject a mismatched fixture and uninstall in a test profile. | Match version and checksums. Never start a cancelled installer. Preserve user data. |
