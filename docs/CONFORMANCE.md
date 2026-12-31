# Bear Design review · 2026-12-31

This change started at [95502a1](https://github.com/xTheBearx/bear-player/commit/95502a1a36c48ebf1f759eabd48100f8cba4b617).
The [strict gate](QUALITY.md) remains open. This record distinguishes
what changed from the evidence needed to sign it off. Every outstanding
finding still counts. The [original adoption measurements](MEASUREMENTS.md)
describe a different revision.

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
| 12 | Connect shortcuts, menu commands and Help to the command catalog. | Check dispatch, aliases and context actions. Audit remaining hand-authored menu labels. |
| 13 | Scope filtering and Escape to the active search or menu. | Search terms, empty results, focus and dismissal |
| 14 | Separate queue selection and playback, with range selection and scrolling. | Modifier keys, filtered lists and scroll bounds |
| 15 | Handle slider steps, pointer input and reset separately from seeking. | Test endpoints, image timing and transport gestures |
| 16 | Keep four ordered Help commands and move statistics and reports to View. | Command order, F1, F3 and About version |
| 17 | Embed searchable [offline Help](HELP.md). | Topic order, search, scrolling and the shortcut list |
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
| 33 | Split AC-3 block stages, HEVC shape search, DVD menu decoding and AV1 restoration. | Complexity and nesting still exceed limits elsewhere. |
| 34 | Group inputs and extract stages for desktop and codec operations. | More long functions and parameter lists remain. |
| 35 | Separate rendering, input, playback, codec indexing, reconstruction and tests. | Complete remaining [module splits](LARGE-FILES.md). |
| 36 | Shorten changed expressions and preserve generated license text. | Many lines still exceed 80 columns. |
| 37 | Make arithmetic explicit, separate overlapping cases and use sized groups. | Remove remaining Clippy warnings and local allowances. |
| 38 | Document library exports and add executable examples. | Rustdoc passed with missing documentation denied. Two executable examples passed. |
| 39 | Separate desktop event, storage, presentation and update responsibilities. | Review [cyclic module groups](MODULES.md) and controller coupling. |
| 40 | Restore the registered green and yellow square icon. | Check the installed shortcuts and taskbar at multiple sizes. |
| 41 | Add a dark SDL capture and link the current guide and limits. | Retake after visible changes and verify links. |
| 42 | Move long references and measurements. Add decisions, templates and release fragments. | Review the generated [map](CODE-MAP.md). |
| 43 | Specify checkout rules and verify generated files. | Compare native Windows and Linux worktrees. |
| 44 | Keep changes on topic branches with a documented local gate. | Complete independent review and compare the combined tree before merging. |
| 45 | Derive installer metadata from Cargo and check version, notes and signed artifacts. | Follow [release verification](RELEASE.md) before tagging. |
| 46 | Track survey cases, reject missing tools and [measure coverage](COVERAGE.md). | Meet both thresholds and investigate any missing or intermittent cases. |
| 47 | Exercise SDL, the native adapters and installer inputs separately. | Complete the physical matrix below. |

## Native verification matrix

Record OS build, CPU, GPU and driver, audio device, display scale, player
commit and test media for each result. A headless test or cross-build
cannot establish a native pass. All physical rows below remain open.

| Environment | Procedure | Expected behavior |
|---|---|---|
| Windows x64 and Linux x64 | Open and close menus with no dialog, Alt+Tab away for a minute, then return. Repeat with a menu open, paused, playing, seeking, on slow storage and in full screen. | The window responds immediately, no menu action fires, playback state and focus recover. |
| Windows x64 and Linux x64 | Test light, dark, high contrast and reduced motion at 100% and 200%. Move to another display and disconnect it. | The window stays reachable. Controls remain legible, aligned and accessible without animation. |
| Narrator or NVDA and Orca | Traverse with the keyboard only. Open a dialog, change a slider, select queue items, search Help and dismiss it. | Announce names, current values, selection, focus and errors. Background actions stay unavailable during a modal operation. |
| Windows x64 | Test protected playback and the explicit D3D11 sharing path. Reset graphics and hotplug audio. | Respect isolation consent and restore playback or report a useful error. |
| Linux x64 and ARM64 | Install the matching package, play and seek media, switch output, exercise MPRIS and close with a long queue. | Correct architecture and associations, responsive controls, no lost edits. |
| Every distribution | Clean install, upgrade, cancel verification, reject a mismatched fixture and uninstall in a test profile. | Match version and checksums. Never start a cancelled installer. Preserve user data. |
