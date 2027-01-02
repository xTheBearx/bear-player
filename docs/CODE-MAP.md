# Bear Player code map

## Where to start

| Task | Entry points |
|---|---|
| Launch the player or open a queue item | `src/main.rs` in `main` and `Player::start` |
| Handle focus changes, Alt+Tab, drops or keys | `src/desktop/events.rs` in `run` and `handle` |
| Schedule presentation and smooth the audio clock | `src/desktop/events/pacing.rs`, `src/desktop/events/driver.rs`, `src/main/transport.rs` and `src/output.rs` |
| Update only the film surface | `src/desktop/view/present.rs` in `picture_only` and `src/desktop/events/redraw.rs` |
| Open and retire audio queues | `src/output.rs`, `src/main/transport.rs` and `src/main/devices.rs` |
| Reuse a retired worker picture | `src/engine/pictures.rs`, `src/engine/isolated/wire.rs` and `src/engine/isolated/tests.rs` |
| Wake an idle window or deliver job results | `src/wake.rs`, `src/desktop/job.rs`, `src/desktop/events/driver.rs` and `src/desktop/modal.rs` |
| Watch a folder and cancel monitoring | `src/desktop/library.rs` and `src/desktop/library/watch.rs` |
| Check idle and paused redraws | `src/desktop/events/redraw.rs`, `src/desktop/events/driver/redraw_tests.rs` and `src/ui_type/cache.rs` |
| Reduce pictures in the software renderer | `src/main/video.rs`, `src/desktop/view/stage.rs`, `src/color/scaled.rs` and `src/desktop/view/seek.rs` |
| Request block data for a paused frame | `src/movie.rs`, `src/engine/isolated/wire.rs`, `src/engine/isolated/process_tests.rs` and `src/main/tests.rs` |
| Trace the first two pictures and frame delivery | `src/movie/video.rs`, `src/movie/tests.rs`, `src/engine/producer.rs` and `src/engine/isolated/frames.rs` |
| Compare decoding and presentation costs | `docs/PLAYBACK-PERFORMANCE.md`, `examples/benchmark.rs`, `examples/hardware.rs` and `tests/gpu_benchmark.py` |
| Deliver events or recover the display | `src/desktop/events/driver.rs`, `src/desktop/events/keyboard.rs` and `src/desktop/events/lifecycle.rs` |
| Publish accessible controls and handle platform actions | `src/desktop/access.rs`, `src/desktop/access/tree.rs` and `src/desktop/focus.rs` |
| Check keyboard bindings and embedded Help | `src/desktop/keys/catalog.rs`, `docs/HELP.md`, `src/desktop/manual.rs` and `src/desktop/view/guide.rs` |
| Apply desktop design values | `data/design/tokens.json`, `src/desktop/look/tokens.rs`, `src/ui_type.rs` and `tools/quality.py` |
| Match the Windows title bar to the applied theme | `src/desktop/look/title_bar.rs`, `src/desktop/look/windows.rs` and `src/desktop/look/system.rs`, tested in `src/desktop/preferences/tests.rs` |
| Preserve profiles and process storage replies | `src/desktop/files/profile.rs`, `src/desktop/storage.rs` and `src/desktop/storage/tests.rs` |
| Resolve queue edits and deferred saves | `src/desktop/library/edits.rs`, `src/desktop/library/confirm.rs`, `src/desktop/library/lists.rs` and `src/desktop/picker.rs` |
| Configure release signing and updates | `packaging/set-signing-key.ps1`, `packaging/check-publisher.ps1`, `packaging/update.ps1`, `src/desktop/signature.rs` and `tests/sign-update.ps1` |
| Inspect version, signing details and release notes | `src/desktop/view/menus/help.rs`, `src/desktop/help.rs`, `src/desktop/updates.rs` and `src/desktop/signature.rs` |
| Verify installer upgrades and publish a complete draft | `tools/upgrade.py`, `tests/upgrade.ps1`, `tests/upgrade.sh`, `tools/publish.py` and `tests/test_publish_release.py` |
| Verify downloads and release files | `src/desktop/updates/delivery.rs`, `src/desktop/updates/manifest.rs`, `tools/release.py` and `tests/test_release.py` |
| Observe UI stalls or recover a session | `src/desktop/health.rs`, `src/desktop/events/lifecycle.rs`, `src/desktop/session.rs` and `src/desktop/session/tests.rs` |
| Configure keys, tools and preferences | `src/desktop/preferences.rs`, `src/desktop/preferences/keys.rs`, `src/desktop/view/toolbar.rs` and `src/desktop/bindings.rs` |
| Exercise focus changes and playback over time | `src/desktop/restless/focus.rs`, `tests/restless.py` and `src/desktop/soak/mixed.rs` |
| Add or change a menu command | `src/desktop/commands.rs` in `Player::action` and the row builders in `src/desktop/view/menus.rs` |
| Choose a value from a side menu | `src/desktop/choices.rs`, `src/desktop/cascade.rs` and `src/desktop/view/flyout.rs`, exercised by `src/desktop/exercise.rs` |
| Preview text captions | `src/desktop/captions/editor.rs`, `src/desktop/view/style.rs` and `src/desktop/captions/tests.rs` |
| Preview or revert audio effects | `src/desktop/sound.rs`, `src/dsp/settings.rs` and `src/desktop/view/panel.rs` |
| Stage settings before applying | `src/desktop/preferences.rs`, `src/desktop/view/preferences_dialog.rs` and `src/desktop/preferences/tests.rs` |
| Change drawing, hit targets or overlays | `src/desktop/view/present.rs` in `present` and `layout` |
| Keep the last picture visible while seeking | `src/desktop/view/stage.rs` in `stage` and `video`, tested in `src/desktop/view/seek.rs` |
| Adjust still-image timing | `src/desktop/slideshow.rs`, `src/engine/slides.rs` and `src/desktop/view/still.rs`, tested in `src/desktop/exercise/slides.rs` |
| Add a photo format or adjust image timing | `src/photos.rs`, `src/photos/series.rs`, `src/photos/xl.rs`, `src/photos/raster.rs` and `tests/photos.rs` |
| Change photo zoom, pan or transparency | `src/desktop/picture/photo.rs`, `src/desktop/picture/pixels.rs`, `src/desktop/events.rs` and `src/desktop/exercise/slides.rs` |
| Preserve image precision through playback and export | `src/engine/isolated/photo.rs`, `src/engine/pictures.rs`, `src/desktop/capture.rs` and `src/png.rs` |
| Load animation windows or a native photo region | `src/photos/animation.rs`, `src/photos/region.rs`, `src/desktop/tiles.rs` and `tests/photos/limits.rs` |
| Change decoder isolation or hardware consent | `src/desktop/decoder.rs`, `src/desktop/view/menus/decoder.rs`, `src/engine/startup.rs` and `src/engine/isolated.rs`, tested in `src/desktop/decoder/tests.rs` |
| Share video surfaces on Linux | `src/hardware/direct.rs`, `src/hardware/vaapi/export.rs`, `src/engine/direct.rs` and `src/desktop/card/opengl/dma.rs` |
| Share video textures on Windows | `src/hardware/sharing.rs`, `src/hardware/d3d11/shared.rs`, `src/desktop/card/direct3d11/shared.rs` and `src/desktop/card/direct3d11/playback.rs` |
| Manage still colors and display precision | `src/photos/colors.rs`, `src/desktop/card/deep.rs` and `src/desktop/view/deep.rs` |
| Change the gallery or transitions | `src/desktop/gallery.rs`, `src/desktop/view/transitions.rs` and `src/desktop/gallery/tests.rs` |
| Warm neighboring items or defer metadata | `src/desktop/preload.rs`, `src/engine/startup.rs` and `src/engine/metadata.rs` |
| Analyze playback or export a loop | `src/desktop/analysis.rs`, `src/desktop/analysis/meter.rs`, `src/desktop/segment.rs` and `src/desktop/segment/tests.rs` |
| Debug transport, seeking or cancellation | `src/engine/startup.rs` in `open` and `src/engine/producer.rs` in `produce_segment` |
| Change decoder worker messages | `src/engine/isolated/frames.rs` in `send_part` and `read_news`, then the worker tests beside them |
| Configure an audio codec or unpack raw pictures | `src/codec/audio.rs`, `src/codec/uncompressed.rs` and `src/images.rs` |
| Track audio position across APE metadata | `src/packets.rs` and its short-tag and progress regressions |
| Compare decoding before and after a change | `tests/codec_parity.py`, `tests/compat.py` and `examples/survey.rs` |
| Follow a HEVC access unit | `src/hevc/mod.rs`, `src/hevc/slices.rs`, `src/hevc/decoding.rs` and `src/hevc/unit/reconstruction.rs` |
| Trace decoder startup | `src/main.rs`, `src/isolation/mod.rs` and `src/isolation/windows/launch.rs` |
| Add a media type or find a decoder | `src/lib.rs` in `Media::open`, the format reader in `src/demux/` and the codec module below |
| Resolve playlist entries and subtitles | `src/text.rs` in `parse_playlist` and `subtitles` |
| Open a network stream | `src/network.rs` in `fetch` and `open` |
| Test late UDP joins and RTP packet order | `tests/rtp_video.py` and `tests/test_rtp_video.py` |
| Test menu interactions and media controls | `src/desktop/restless.rs`, `src/desktop/mpris_tests.rs` and `tests/desktop_bus.py` |
| Investigate slow H.264 repair | `src/repair/avc/trials.rs`, `examples/hostile.rs` and `tests/hostile.py` |
| Repair an incomplete recording | `src/repair.rs` in `repair`, `src/repair/parts.rs`, `src/repair/scan/units.rs` and `tests/repair_packets.py` |
| Recover HEVC settings | `src/repair/settings.rs`, `src/repair/hevc.rs` in `search`, `src/repair/hevc/x265.rs` and `tests/repair.py` |
| Decide HEVC bit depth and save alternatives | `src/repair/depth.rs`, `src/repair/depth/evidence.rs`, `src/hevc/evidence.rs`, `src/desktop/mend.rs` and `tests/repair_depth.py` |
| Save and verify repaired tracks | `src/repair/depth/output/writer.rs`, `src/repair/wrap/assemble.rs` and `src/repair/depth/verify.rs` |
| Preserve HEVC colour and HDR metadata | `src/repair/hdr.rs`, `src/repair/hdr/static_hdr.rs` and `src/hevc/probe.rs` |
| Preview, report or batch repairs | `src/repair/depth/preview.rs`, `src/desktop/mend/activity.rs`, `src/desktop/view/preview.rs`, `examples/repair.rs` and `tests/repair_options.py` |
| Add a reference comparison | `tests/codecs.py` in `main`, the stream family in `tests/codec_cases/` and `Reference` in `reference.py` |
| Reproduce WMA Voice calibration | [Table guide](WMA-TABLES.md) and the three calibration scripts in `tests/` |
| Extend verification or packaging | `tests/local.py` in `STEPS`, `packaging/linux.py` and `packaging/windows.ps1` |

## Source index

Run `python tools/code_map.py --write` after adding or moving code or
changing an opening description. Edit the source for changes below.

<!-- source index -->

| File | Responsibility |
|---|---|
| [`build.rs`](../build.rs) | Gives the Windows program its icon, which Explorer, the task bar and the installer show. |
| [`examples/benchmark.rs`](../examples/benchmark.rs) | Measure the bounded playback path without window or device pacing. |
| [`examples/channels.rs`](../examples/channels.rs) | Write all channels of a file as 32-bit numbers, eight for each moment, in the order of WAVE files. |
| [`examples/chapters.rs`](../examples/chapters.rs) | Print the chapter list for each input file. |
| [`examples/check.rs`](../examples/check.rs) | Report the dimensions, sample rate and decoded lengths of local media. |
| [`examples/compare_pcm.rs`](../examples/compare_pcm.rs) | Compare real encoder samples with a trusted PCM export without resampling, normalizing, trimming, or asking the reference decoder to run on this host. |
| [`examples/conform.rs`](../examples/conform.rs) | Print a digest of every decoded picture before colour conversion. |
| [`examples/details.rs`](../examples/details.rs) | Print what a file is and what made it. |
| [`examples/hardware.rs`](../examples/hardware.rs) | Decode videos on the graphics card and compare every picture with what the processor makes of it. |
| [`examples/hostile.rs`](../examples/hostile.rs) | Play files that were damaged at random, as the player does it, and report what must never happen: a crash, a panic, an endless loop, too much memory or a picture of the wrong size. |
| [`examples/inspect.rs`](../examples/inspect.rs) | Print the same information carried by each desktop video queue entry. |
| [`examples/lifetime.rs`](../examples/lifetime.rs) | Run separately from the parallel test harness. |
| [`examples/partial.rs`](../examples/partial.rs) | Compare playback of a damaged or partly downloaded file with the whole one. |
| [`examples/pcm.rs`](../examples/pcm.rs) | Write decoded PCM to standard output for sample comparisons. |
| [`examples/recovery.rs`](../examples/recovery.rs) | Integration check with deliberately damaged, independently muxed packets. |
| [`examples/remote.rs`](../examples/remote.rs) | Compare network playback with the corresponding local recording. |
| [`examples/repair.rs`](../examples/repair.rs) | Repair recordings, preview HEVC interpretations and report verification. |
| [`examples/rgb.rs`](../examples/rgb.rs) | Stream RGB frames for comparison with reference pictures. |
| [`examples/seek.rs`](../examples/seek.rs) | Compare the bounded desktop playback path with a complete decode of short fixtures. |
| [`examples/survey.rs`](../examples/survey.rs) | Play a file from start to end through the bounded playback path and report how far it got. |
| [`examples/sync.rs`](../examples/sync.rs) | Report decoded flash and click onsets on the indexed playback timeline. |
| [`examples/trace.rs`](../examples/trace.rs) | Print everything that playback of a file delivers, one line a picture: digests of the pixels and of the inspector's data, the field order and the number of passed over packets. |
| [`examples/tracks.rs`](../examples/tracks.rs) | Inspect audio and video track selection in a recording. |
| [`packaging/check-publisher.ps1`](../packaging/check-publisher.ps1) | Require the signing key and certificate built into the player. |
| [`packaging/icons.sh`](../packaging/icons.sh) | Rebuild the desktop and installer images from the registered Bear mark. |
| [`packaging/linux-old.sh`](../packaging/linux-old.sh) | Build for the oldest supported Linux system in Docker. |
| [`packaging/linux.py`](../packaging/linux.py) | Build and unpack-check a Debian package from a release binary. |
| [`packaging/notices.py`](../packaging/notices.py) | Write THIRD-PARTY.txt: whose work Bear Player contains or refers to. |
| [`packaging/set-signing-key.ps1`](../packaging/set-signing-key.ps1) | Configure GitHub release secrets using the original Bear Torrent PFX. |
| [`packaging/test-signing-key.ps1`](../packaging/test-signing-key.ps1) | Exercise release provisioning offline with a temporary key and a fake CLI. |
| [`packaging/update.ps1`](../packaging/update.ps1) | Write and sign the list of installers that the player checks before it installs an update. |
| [`packaging/windows.ps1`](../packaging/windows.ps1) | Package and sign the Windows player and installer. |
| [`src/aac/block.rs`](../src/aac/block.rs) | Read AAC block elements, apply coupling and mix their channels. |
| [`src/aac/channel.rs`](../src/aac/channel.rs) | Decode AAC window groups, spectral coefficients and temporal noise filters. |
| [`src/aac/layout.rs`](../src/aac/layout.rs) | Resolve AAC channel arrangements and tagged program configurations. |
| [`src/aac/synthesis.rs`](../src/aac/synthesis.rs) | Predict and overlap AAC spectra to produce one channel of PCM. |
| [`src/aac/tests.rs`](../src/aac/tests.rs) | Bit-exact AAC syntax boundaries and channel side information. |
| [`src/aac.rs`](../src/aac.rs) | MPEG-4 AAC: Main, Low Complexity and Long Term Prediction profiles with 1024 or 960 coefficients and any channel arrangement. |
| [`src/ac3/allocation.rs`](../src/ac3/allocation.rs) | AC-3 logarithmic power, masking and bit allocation (tables 6.14–16). |
| [`src/ac3/block.rs`](../src/ac3/block.rs) | Read one AC-3 audio block in bitstream order, then synthesize 256 frames. |
| [`src/ac3/coupling.rs`](../src/ac3/coupling.rs) | Speaker routing and standard or enhanced coupling for one audio block. |
| [`src/ac3/enhanced.rs`](../src/ac3/enhanced.rs) | E-AC-3 syncframe metadata, exponent strategies and optional block controls. |
| [`src/ac3/hybrid.rs`](../src/ac3/hybrid.rs) | ETSI TS 102 366, Annex E.2.4. |
| [`src/ac3/spectral.rs`](../src/ac3/spectral.rs) | ETSI TS 102 366 E.1.2.4 and E.2.6. |
| [`src/ac3/tests.rs`](../src/ac3/tests.rs) | AC-3 allocation, coupling and E-AC-3 metadata boundary cases. |
| [`src/ac3/transient.rs`](../src/ac3/transient.rs) | E-AC-3 transient correction on original samples before mixing. |
| [`src/ac3/vectors/high.rs`](../src/ac3/vectors/high.rs) | ETSI TS 102 366, Annex E.3. |
| [`src/ac3/vectors/low.rs`](../src/ac3/vectors/low.rs) | ETSI TS 102 366, Annex E.3. |
| [`src/ac3/vectors.rs`](../src/ac3/vectors.rs) | ETSI TS 102 366, Annex E.3. |
| [`src/ac3.rs`](../src/ac3.rs) | ETSI TS 102 366, sections 4-7. |
| [`src/alac.rs`](../src/alac.rs) | Apple Lossless. |
| [`src/antivirus.rs`](../src/antivirus.rs) | Session-only, optional local scanning. |
| [`src/asf/headers.rs`](../src/asf/headers.rs) | Read ASF stream headers from memory or a seekable file. |
| [`src/asf/packet.rs`](../src/asf/packet.rs) | Reassemble selected ASF objects from full, partial and compressed payloads. |
| [`src/asf/pictures.rs`](../src/asf/pictures.rs) | Build ASF picture order and timelines, then decode in dependency order. |
| [`src/asf/playback.rs`](../src/asf/playback.rs) | Open an indexed ASF video, schedule frames and align its audio. |
| [`src/asf/quick/alignment.rs`](../src/asf/quick/alignment.rs) | Align the indexed audio stream with its partial view. |
| [`src/asf/quick/startup.rs`](../src/asf/quick/startup.rs) | Establish the shared ASF timeline and sample it for seek support. |
| [`src/asf/quick.rs`](../src/asf/quick.rs) | Start of an ASF film without reading all of the file first, like the start of other films in movie/quick.rs. |
| [`src/asf/tests.rs`](../src/asf/tests.rs) | Check compressed payloads and fragmented object boundaries. |
| [`src/asf.rs`](../src/asf.rs) | Map ASF payloads to a seekable elementary stream. |
| [`src/av1/block/inter.rs`](../src/av1/block/inter.rs) | Inter prediction modes, reference frames and motion vectors. |
| [`src/av1/block/intra.rs`](../src/av1/block/intra.rs) | Intra modes, segmentation, skip flags and block deltas. |
| [`src/av1/block/log.rs`](../src/av1/block/log.rs) | Recording and replaying parsed blocks, warp parameters and palettes. |
| [`src/av1/block/palette.rs`](../src/av1/block/palette.rs) | Palette colours and token decoding for intra prediction. |
| [`src/av1/block/partition.rs`](../src/av1/block/partition.rs) | Partition tree traversal, edge handling and neighbour updates. |
| [`src/av1/block/references.rs`](../src/av1/block/references.rs) | Decode single and compound reference indices and their contexts. |
| [`src/av1/block/restoration.rs`](../src/av1/block/restoration.rs) | Loop restoration unit syntax and filter parameters. |
| [`src/av1/block/transform.rs`](../src/av1/block/transform.rs) | Block transform sizes and neighbour state. |
| [`src/av1/block/vectors.rs`](../src/av1/block/vectors.rs) | Select predicted vectors and decode signed motion components. |
| [`src/av1/block.rs`](../src/av1/block.rs) | Tile, partition and mode information syntax (sections 5.11.1 to 5.11.33). |
| [`src/av1/cdef.rs`](../src/av1/cdef.rs) | Constrained directional enhancement (section 7.15 of the specification). |
| [`src/av1/cdf.rs`](../src/av1/cdf.rs) | Adaptive probabilities of one frame (section 8.3 of the specification). |
| [`src/av1/cdf_tables/base/q0_to_20.rs`](../src/av1/cdf_tables/base/q0_to_20.rs) | Initial base probabilities for quantizer indices 0 through 20. |
| [`src/av1/cdf_tables/base/q121_to_255.rs`](../src/av1/cdf_tables/base/q121_to_255.rs) | Initial base probabilities for quantizer indices 121 through 255. |
| [`src/av1/cdf_tables/base/q21_to_60.rs`](../src/av1/cdf_tables/base/q21_to_60.rs) | Initial base probabilities for quantizer indices 21 through 60. |
| [`src/av1/cdf_tables/base/q61_to_120.rs`](../src/av1/cdf_tables/base/q61_to_120.rs) | Initial base probabilities for quantizer indices 61 through 120. |
| [`src/av1/cdf_tables/base.rs`](../src/av1/cdf_tables/base.rs) | Base magnitudes indexed by transform and coefficient context. |
| [`src/av1/cdf_tables/defaults.rs`](../src/av1/cdf_tables/defaults.rs) | Coefficient context layouts and initial probabilities shared by all quantizer ranges. |
| [`src/av1/cdf_tables/end.rs`](../src/av1/cdf_tables/end.rs) | End-of-block positions and extra bits. |
| [`src/av1/cdf_tables/extra.rs`](../src/av1/cdf_tables/extra.rs) | Extra binary symbols after the end-of-block position. |
| [`src/av1/cdf_tables/intra.rs`](../src/av1/cdf_tables/intra.rs) | Intra prediction, partitioning and transform sizes. |
| [`src/av1/cdf_tables/motion.rs`](../src/av1/cdf_tables/motion.rs) | Motion vectors, references and palette symbols. |
| [`src/av1/cdf_tables/prediction.rs`](../src/av1/cdf_tables/prediction.rs) | Transform choices, compound prediction and restoration. |
| [`src/av1/cdf_tables/range/q0_to_20.rs`](../src/av1/cdf_tables/range/q0_to_20.rs) | Initial range probabilities for quantizer indices 0 through 20. |
| [`src/av1/cdf_tables/range/q121_to_255.rs`](../src/av1/cdf_tables/range/q121_to_255.rs) | Initial range probabilities for quantizer indices 121 through 255. |
| [`src/av1/cdf_tables/range/q21_to_60.rs`](../src/av1/cdf_tables/range/q21_to_60.rs) | Initial range probabilities for quantizer indices 21 through 60. |
| [`src/av1/cdf_tables/range/q61_to_120.rs`](../src/av1/cdf_tables/range/q61_to_120.rs) | Initial range probabilities for quantizer indices 61 through 120. |
| [`src/av1/cdf_tables/range.rs`](../src/av1/cdf_tables/range.rs) | Additional magnitude symbols for larger coefficients. |
| [`src/av1/cdf_tables/sign.rs`](../src/av1/cdf_tables/sign.rs) | DC sign and final coefficient magnitudes. |
| [`src/av1/cdf_tables/skip.rs`](../src/av1/cdf_tables/skip.rs) | Transform block skip probabilities by quantizer. |
| [`src/av1/cdf_tables.rs`](../src/av1/cdf_tables.rs) | AV1 default probabilities (section 9.4), ending each CDF with its adaptation counter. |
| [`src/av1/deblock.rs`](../src/av1/deblock.rs) | Deblocking (section 7.14 of the specification). |
| [`src/av1/decode.rs`](../src/av1/decode.rs) | Decode superblock rows, publish reference state and replay split jobs. |
| [`src/av1/frames.rs`](../src/av1/frames.rs) | Collect AV1 frame units and publish references only after successful submission. |
| [`src/av1/grain.rs`](../src/av1/grain.rs) | Film grain synthesis (section 7.18.3 of the specification). |
| [`src/av1/hardware/dxva.rs`](../src/av1/hardware/dxva.rs) | DirectX picture parameters and tile descriptors. |
| [`src/av1/hardware/va.rs`](../src/av1/hardware/va.rs) | VA-API picture parameters and tile slices. |
| [`src/av1/hardware.rs`](../src/av1/hardware.rs) | Description of frames for decoding by a graphics card. |
| [`src/av1/header/frame.rs`](../src/av1/header/frame.rs) | Uncompressed frame header, prediction references and tile geometry. |
| [`src/av1/header/geometry.rs`](../src/av1/header/geometry.rs) | Coded and rendered sizes, super-resolution and tile boundaries. |
| [`src/av1/header/parameters.rs`](../src/av1/header/parameters.rs) | Frame quantization, segmentation, filtering and motion syntax. |
| [`src/av1/header/sequence.rs`](../src/av1/header/sequence.rs) | Operating points, sequence dimensions and colour configuration. |
| [`src/av1/header.rs`](../src/av1/header.rs) | Sequence and frame headers (sections 5.5 and 5.9 of the specification). |
| [`src/av1/inter/masks.rs`](../src/av1/inter/masks.rs) | Inter-intra and compound masks for the current prediction. |
| [`src/av1/inter/motion/filter.rs`](../src/av1/inter/motion/filter.rs) | Fractional interpolation for direct and compound motion. |
| [`src/av1/inter/motion/scaled.rs`](../src/av1/inter/motion/scaled.rs) | Resampling when the reference dimensions differ from the current picture. |
| [`src/av1/inter/motion.rs`](../src/av1/inter/motion.rs) | Warped, scaled and translational sample prediction. |
| [`src/av1/inter/tests.rs`](../src/av1/inter/tests.rs) | Compound prediction and output padding. |
| [`src/av1/inter/wedges.rs`](../src/av1/inter/wedges.rs) | Wedge mask construction by block shape, sign and index. |
| [`src/av1/inter/workspace.rs`](../src/av1/inter/workspace.rs) | Prediction, edge padding and intermediate samples for AV1 motion compensation. |
| [`src/av1/inter.rs`](../src/av1/inter.rs) | Inter prediction (section 7.11.3 of the specification). |
| [`src/av1/intra/angles.rs`](../src/av1/intra/angles.rs) | Directional prediction, smoothing and interpolating reference edges. |
| [`src/av1/intra.rs`](../src/av1/intra.rs) | Intra prediction (sections 7.11.2, 7.11.4 and 7.11.5 of the specification). |
| [`src/av1/mod.rs`](../src/av1/mod.rs) | AV1 decoder written from the AV1 bitstream specification. |
| [`src/av1/mvpred/fallback.rs`](../src/av1/mvpred/fallback.rs) | Additional spatial candidates when fewer than two vectors match. |
| [`src/av1/mvpred/projection.rs`](../src/av1/mvpred/projection.rs) | Temporal references and 8x8 motion field projection. |
| [`src/av1/mvpred/warp.rs`](../src/av1/mvpred/warp.rs) | Overlapping block eligibility and samples for local warping. |
| [`src/av1/mvpred.rs`](../src/av1/mvpred.rs) | Motion vector prediction (sections 7.9 and 7.10 of the specification). |
| [`src/av1/obu.rs`](../src/av1/obu.rs) | Open bitstream units and raw temporal unit framing. |
| [`src/av1/paint.rs`](../src/av1/paint.rs) | Reconstruction of parsed blocks: prediction and residual. |
| [`src/av1/post.rs`](../src/av1/post.rs) | The filters that follow the reconstruction of a frame. |
| [`src/av1/residual/levels.rs`](../src/av1/residual/levels.rs) | Decode end positions, magnitudes, signs and dequantized coefficients. |
| [`src/av1/residual/walk.rs`](../src/av1/residual/walk.rs) | Transform block traversal and clipping to the coded picture. |
| [`src/av1/residual.rs`](../src/av1/residual.rs) | Transform blocks: coefficient syntax and dequantisation (sections 5.11.34 to 5.11.41 and 7.12.3). |
| [`src/av1/restore.rs`](../src/av1/restore.rs) | Super resolution and loop restoration (sections 7.16 and 7.17). |
| [`src/av1/symbol.rs`](../src/av1/symbol.rs) | Arithmetic decoder of tile data (section 8.2 of the specification). |
| [`src/av1/tables/blocks.rs`](../src/av1/tables/blocks.rs) | Block partitioning, neighbouring modes and transform dimensions. |
| [`src/av1/tables/filters.rs`](../src/av1/tables/filters.rs) | Loop filtering, super-resolution and film grain. |
| [`src/av1/tables/motion.rs`](../src/av1/tables/motion.rs) | Motion projection, interpolation, wedge masks and distance weights. |
| [`src/av1/tables.rs`](../src/av1/tables.rs) | Constant tables of the AV1 specification. |
| [`src/av1/tests.rs`](../src/av1/tests.rs) | Known AV1 key picture and quantized sample results. |
| [`src/av1/transform/dct.rs`](../src/av1/transform/dct.rs) | AV1 inverse DCT rotations and butterflies in specification order. |
| [`src/av1/transform/tests.rs`](../src/av1/transform/tests.rs) | Guard inverse transform ranges, rounding and lane independence. |
| [`src/av1/transform.rs`](../src/av1/transform.rs) | Inverse transforms (section 7.13 of the specification). |
| [`src/av1/units.rs`](../src/av1/units.rs) | Verify AV1 unit lengths, extension headers and raw stream framing. |
| [`src/av1/warp.rs`](../src/av1/warp.rs) | Warped motion (sections 7.11.3.5 to 7.11.3.8 of the specification). |
| [`src/avc/arith.rs`](../src/avc/arith.rs) | Arithmetic decoding engine and context models, ITU-T H.264 section 9.3. |
| [`src/avc/deblock/edges.rs`](../src/avc/deblock/edges.rs) | Map a macroblock boundary onto the planes and sampling grid. |
| [`src/avc/deblock/pixels.rs`](../src/avc/deblock/pixels.rs) | Scalar and vector kernels for filtering a single edge. |
| [`src/avc/deblock.rs`](../src/avc/deblock.rs) | Deblocking filter, ITU-T H.264 section 8.7. |
| [`src/avc/frame/store.rs`](../src/avc/frame/store.rs) | AVC decoded picture buffer and reference list management. |
| [`src/avc/frame.rs`](../src/avc/frame.rs) | Decoded frames with their motion data, picture order counts and the reference picture lists, ITU-T H.264 sections 8.2.1, 8.2.4 and 8.2.5. |
| [`src/avc/hardware.rs`](../src/avc/hardware.rs) | Description of pictures for decoding by a graphics card. |
| [`src/avc/header/tests.rs`](../src/avc/header/tests.rs) | Exercise exact header order and reader boundaries independently of pixels. |
| [`src/avc/header.rs`](../src/avc/header.rs) | Slice headers, ITU-T H.264 section 7.3.3. |
| [`src/avc/inter/tests.rs`](../src/avc/inter/tests.rs) | Compare inter prediction with literal interpolation and field samples. |
| [`src/avc/inter.rs`](../src/avc/inter.rs) | Fractional sample interpolation and weighting, ITU-T H.264 section 8.4.2. |
| [`src/avc/intra.rs`](../src/avc/intra.rs) | Intra prediction, ITU-T H.264 section 8.3. |
| [`src/avc/mod.rs`](../src/avc/mod.rs) | ITU-T H.264 video. |
| [`src/avc/motion/compensate.rs`](../src/avc/motion/compensate.rs) | Fetch, interpolate and weight motion-compensated partitions. |
| [`src/avc/motion/direct.rs`](../src/avc/motion/direct.rs) | Spatial and temporal direct prediction for B slices. |
| [`src/avc/motion.rs`](../src/avc/motion.rs) | Motion vector prediction, direct modes and motion compensation, ITU-T H.264 sections 8.4.1 and 8.4.2. |
| [`src/avc/output.rs`](../src/avc/output.rs) | Convert decoded pictures, publish inspector data and run queued frames. |
| [`src/avc/params/groups.rs`](../src/avc/params/groups.rs) | Flexible macroblock ordering, H.264 section 8.2.2. |
| [`src/avc/params.rs`](../src/avc/params.rs) | Sequence and picture parameter sets, ITU-T H.264 sections 7.3.2 and 7.4.2. |
| [`src/avc/picture.rs`](../src/avc/picture.rs) | Picture lifecycle, including field pairing, gap recovery and filtering. |
| [`src/avc/pipeline.rs`](../src/avc/pipeline.rs) | Route slice partitions to immediate decoding or a queued picture. |
| [`src/avc/probe.rs`](../src/avc/probe.rs) | Decode slices with parameters that are only assumed, to find the ones that a stream was made with after its parameter sets were lost. |
| [`src/avc/read.rs`](../src/avc/read.rs) | Bit reader over an unescaped payload. |
| [`src/avc/recon.rs`](../src/avc/recon.rs) | Reconstruction of macroblocks from predictions and coefficients. |
| [`src/avc/sample.rs`](../src/avc/sample.rs) | Sample storage for eight-bit and deeper pictures. |
| [`src/avc/scan.rs`](../src/avc/scan.rs) | Finds pictures and their display order without decoding samples. |
| [`src/avc/sets.rs`](../src/avc/sets.rs) | Parameter sets in use. |
| [`src/avc/slice/macroblock.rs`](../src/avc/slice/macroblock.rs) | Macroblock types, prediction modes and raw PCM samples. |
| [`src/avc/slice/motion.rs`](../src/avc/slice/motion.rs) | Motion partitions, reference indices and predictors for P and B slices. |
| [`src/avc/slice/residual/luma.rs`](../src/avc/slice/residual/luma.rs) | Luma-style coefficient reconstruction, including full-resolution chroma. |
| [`src/avc/slice/residual.rs`](../src/avc/slice/residual.rs) | Coefficient contexts and residual decoding for luma and chroma. |
| [`src/avc/slice/run.rs`](../src/avc/slice/run.rs) | Addressing and skip state for one H.264 slice (section 7.3.4). |
| [`src/avc/slice/syntax.rs`](../src/avc/slice/syntax.rs) | Entropy syntax for macroblock types, motion differences and quantizers. |
| [`src/avc/slice.rs`](../src/avc/slice.rs) | Macroblock layer of a slice, ITU-T H.264 sections 7.3.4 and 7.3.5. |
| [`src/avc/switching.rs`](../src/avc/switching.rs) | Switching pictures of the extended profile, sections 8.6.1 and 8.6.2. |
| [`src/avc/tables.rs`](../src/avc/tables.rs) | H.264 section 9.3 initialization parameters and probability transitions. |
| [`src/avc/tests/groups.rs`](../src/avc/tests/groups.rs) | Group maps derived from a sequence in a decoded AVC fixture. |
| [`src/avc/tests.rs`](../src/avc/tests.rs) | Damaged streams and starts in the middle. |
| [`src/avc/transform.rs`](../src/avc/transform.rs) | Inverse transforms, ITU-T H.264 section 8.5. |
| [`src/avc/vlc.rs`](../src/avc/vlc.rs) | Variable length residual blocks, ITU-T H.264 section 9.2. |
| [`src/binary.rs`](../src/binary.rs) | Read integer fields and bounded container chunks without owning a decoder. |
| [`src/bitmap/pgs.rs`](../src/bitmap/pgs.rs) | PGS palette updates, object fragments and timed display sets. |
| [`src/bitmap.rs`](../src/bitmap.rs) | External bitmap subtitle tracks. |
| [`src/bits.rs`](../src/bits.rs) | A leading one preserves the length of each prefix, including leading zeroes. |
| [`src/camera/dct.rs`](../src/camera/dct.rs) | Inverse 8 × 8 DCT in the integer precisions common for these formats. |
| [`src/camera/dv/codes.rs`](../src/camera/dv/codes.rs) | DV variable-length codes, scan order and dequantization tables. |
| [`src/camera/dv/layout.rs`](../src/camera/dv/layout.rs) | Place DV macroblocks and interleave field and chroma samples. |
| [`src/camera/dv/segment.rs`](../src/camera/dv/segment.rs) | Read shared DV coefficient data and retry damaged segments separately. |
| [`src/camera/dv/tests.rs`](../src/camera/dv/tests.rs) | Digital Video frame geometry and sample extraction checks. |
| [`src/camera/dv.rs`](../src/camera/dv.rs) | DV after IEC 61834, SMPTE 314M and 370M: 25, 50 and 100 Mb/s. |
| [`src/camera/mod.rs`](../src/camera/mod.rs) | Formats of cameras and editing systems. |
| [`src/camera/prores.rs`](../src/camera/prores.rs) | Apple ProRes after SMPTE RDD 36: the 4:2:2 profiles with ten bits and 4:4:4 with twelve. |
| [`src/camera/vc3/books.rs`](../src/camera/vc3/books.rs) | VC-3 lookup tables and prefix decoding for runs and coefficients. |
| [`src/camera/vc3/header.rs`](../src/camera/vc3/header.rs) | VC-3 compression identifiers and picture header fields. |
| [`src/camera/vc3.rs`](../src/camera/vc3.rs) | VC-3 after SMPTE ST 2019-1, known as Avid DNxHD and DNxHR. |
| [`src/chapters.rs`](../src/chapters.rs) | Read chapter markers and names from media containers. |
| [`src/codec/audio.rs`](../src/codec/audio.rs) | Sound decoder selection, audio packets and state after seeking. |
| [`src/codec/drawing.rs`](../src/codec/drawing.rs) | Move pictures between asynchronous codec jobs and the movie queue. |
| [`src/codec/serial.rs`](../src/codec/serial.rs) | Synchronous video codecs and independent frame formats. |
| [`src/codec/uncompressed.rs`](../src/codec/uncompressed.rs) | Uncompressed pictures from AVI, QuickTime and Matroska files. |
| [`src/codec.rs`](../src/codec.rs) | One interface to all decoders. |
| [`src/codec_tests.rs`](../src/codec_tests.rs) | Tests of the VP8, VP9 and AV1 decoders with small streams. |
| [`src/coeff.rs`](../src/coeff.rs) | MPEG audio synthesis window and decoder coefficients. |
| [`src/color/conversion.rs`](../src/color/conversion.rs) | Convert planar signals and tone map HDR for an SDR display. |
| [`src/color/parallel.rs`](../src/color/parallel.rs) | Process independent output rows without nesting decoder thread pools. |
| [`src/color/rows.rs`](../src/color/rows.rs) | Planar 4:2:0, limited-range BT.601. |
| [`src/color/scaled.rs`](../src/color/scaled.rs) | Convert only the YUV samples visible in a software texture. |
| [`src/color.rs`](../src/color.rs) | Planar storage, colour metadata and conversion for decoded pictures. |
| [`src/com.rs`](../src/com.rs) | What the interfaces of Direct3D have in common. |
| [`src/containers.rs`](../src/containers.rs) | Select container readers and configure picture decoding for Media. |
| [`src/dash.rs`](../src/dash.rs) | Static, single-period MPEG-DASH manifests. |
| [`src/demux/avi/finish.rs`](../src/demux/avi/finish.rs) | Rebuild missing chunks, synchronize tracks and prepare packets for decoding. |
| [`src/demux/avi/indexes.rs`](../src/demux/avi/indexes.rs) | Locate AVI chunks from legacy and OpenDML indexes. |
| [`src/demux/avi/streams.rs`](../src/demux/avi/streams.rs) | Interpret AVI bitmap, WAVE and stream descriptions. |
| [`src/demux/avi.rs`](../src/demux/avi.rs) | RIFF AVI with OpenDML extensions. |
| [`src/demux/dv.rs`](../src/demux/dv.rs) | DV and DNxHD without a container. |
| [`src/demux/flv.rs`](../src/demux/flv.rs) | Flash Video: AVC, HEVC, VVC, AV1 and VP9 pictures with AAC, MP3 and PCM sound, including the extended tags of Enhanced RTMP. |
| [`src/demux/frames/audio.rs`](../src/demux/frames/audio.rs) | Split self-contained sound frames and recover their timing and channel counts. |
| [`src/demux/frames/mpeg.rs`](../src/demux/frames/mpeg.rs) | Group MPEG fields and reorder reference frames in MPEG-1, MPEG-2 and Part 2 streams. |
| [`src/demux/frames/nal.rs`](../src/demux/frames/nal.rs) | Distinguish parameter sets, picture starts and additional layers by codec. |
| [`src/demux/frames/ordering.rs`](../src/demux/frames/ordering.rs) | Apply display order, random access and visibility rules to indexed packets. |
| [`src/demux/frames/recovery.rs`](../src/demux/frames/recovery.rs) | Recognize length-prefixed NAL units and recover tracks when an index is missing. |
| [`src/demux/frames.rs`](../src/demux/frames.rs) | Find packets inside elementary streams, and put pictures that only have decoding times into display order. |
| [`src/demux/input.rs`](../src/demux/input.rs) | Positioned reads and detection of missing data in partly downloaded files. |
| [`src/demux/mkv/cluster.rs`](../src/demux/mkv/cluster.rs) | Recover cluster boundaries and turn Matroska blocks into timed packets and cues. |
| [`src/demux/mkv/tests.rs`](../src/demux/mkv/tests.rs) | Exercise incremental Matroska reading using tiny, hand-built EBML elements. |
| [`src/demux/mkv/tracks.rs`](../src/demux/mkv/tracks.rs) | Read Matroska track entries and recover missing tracks by packet signature. |
| [`src/demux/mkv.rs`](../src/demux/mkv.rs) | Matroska and WebM. |
| [`src/demux/mod.rs`](../src/demux/mod.rs) | One description for every container: tracks of packets with times. |
| [`src/demux/mp4/codecs.rs`](../src/demux/mp4/codecs.rs) | Read ISO and QuickTime video and audio sample descriptions. |
| [`src/demux/mp4/descriptions.rs`](../src/demux/mp4/descriptions.rs) | Read MP4 track names, edits and changes of codec configuration. |
| [`src/demux/mp4/fragments.rs`](../src/demux/mp4/fragments.rs) | Apply per-track fragment defaults and per-run sample overrides. |
| [`src/demux/mp4/metadata.rs`](../src/demux/mp4/metadata.rs) | Decode user data, iTunes priming and single-range edit lists. |
| [`src/demux/mp4/samples.rs`](../src/demux/mp4/samples.rs) | Build the MP4 packet index from sample tables and keyframe marks. |
| [`src/demux/mp4/tracks.rs`](../src/demux/mp4/tracks.rs) | MP4 track identities, timing, edit lists and chapter references. |
| [`src/demux/mp4.rs`](../src/demux/mp4.rs) | ISO 14496-12 base media and QuickTime files, whole or fragmented. |
| [`src/demux/mxf/audio.rs`](../src/demux/mxf/audio.rs) | Interpret MXF PCM and compressed audio, group voices and timestamp sound packets. |
| [`src/demux/mxf/descriptors.rs`](../src/demux/mxf/descriptors.rs) | Map MXF picture labels, private headers and uncompressed pixel layouts. |
| [`src/demux/mxf/metadata.rs`](../src/demux/mxf/metadata.rs) | Connect package descriptions to streams and read creator and time code metadata. |
| [`src/demux/mxf/tests.rs`](../src/demux/mxf/tests.rs) | MXF headers, timecode and track pairing regressions. |
| [`src/demux/mxf/video.rs`](../src/demux/mxf/video.rs) | Build MXF video packets from individual elements, fixed strides or picture headers. |
| [`src/demux/mxf/walk.rs`](../src/demux/mxf/walk.rs) | Walk KLV elements and reconstruct content packages after damaged partitions. |
| [`src/demux/mxf.rs`](../src/demux/mxf.rs) | MXF, SMPTE ST 377: files of cameras and editing systems. |
| [`src/demux/names.rs`](../src/demux/names.rs) | Codec display names, with explicit routing for each supported format. |
| [`src/demux/ogg/headers.rs`](../src/demux/ogg/headers.rs) | Interpret codec-specific header packets and OGM stream metadata. |
| [`src/demux/ogg/page.rs`](../src/demux/ogg/page.rs) | Reassemble packets across page boundaries and handle gaps and chained streams. |
| [`src/demux/ogg.rs`](../src/demux/ogg.rs) | Ogg with video, sound and OGM headers. |
| [`src/demux/probe.rs`](../src/demux/probe.rs) | Select a demuxer by the contents and recover timing for incomplete files. |
| [`src/demux/raw.rs`](../src/demux/raw.rs) | Streams without a container: byte streams with start codes, and IVF. |
| [`src/demux/start.rs`](../src/demux/start.rs) | Films that play before all of the file has been read. |
| [`src/demux/ts/program.rs`](../src/demux/ts/program.rs) | Read program stream packs and DVD private substreams. |
| [`src/demux/ts/tables.rs`](../src/demux/ts/tables.rs) | Collect transport tables, select a program and resolve its stream descriptors. |
| [`src/demux/ts/transport.rs`](../src/demux/ts/transport.rs) | Read transport packets, recover synchronization and reassemble split PES headers. |
| [`src/demux/ts.rs`](../src/demux/ts.rs) | H.222.0 / ISO 13818-1 transport and program streams. |
| [`src/desktop/access/tree.rs`](../src/desktop/access/tree.rs) | Describe the controls from the same draw pass that owns pointer events. |
| [`src/desktop/access.rs`](../src/desktop/access.rs) | Deliver platform accessibility requests on the SDL event thread. |
| [`src/desktop/analysis/meter.rs`](../src/desktop/analysis/meter.rs) | Bounded analysis of local media using the playback worker. |
| [`src/desktop/analysis.rs`](../src/desktop/analysis.rs) | Explicit local timeline analysis. |
| [`src/desktop/associations/linux.rs`](../src/desktop/associations/linux.rs) | Install local desktop entries and refresh requested MIME associations. |
| [`src/desktop/associations.rs`](../src/desktop/associations.rs) | Keep folder ingestion and the default-app picker on one extension list. |
| [`src/desktop/awake.rs`](../src/desktop/awake.rs) | Whether the computer may turn off the screen or sleep. |
| [`src/desktop/bindings.rs`](../src/desktop/bindings.rs) | Parse the keyboard and wheel commands allowed in bindings.txt. |
| [`src/desktop/captions/editor.rs`](../src/desktop/captions/editor.rs) | Stage caption choices separately from the active tracks and timing. |
| [`src/desktop/captions/tests.rs`](../src/desktop/captions/tests.rs) | Verify caption appearance transactions, keyboard selection and SDL hits. |
| [`src/desktop/captions.rs`](../src/desktop/captions.rs) | Draw text and bitmap caption tracks with user-selected styles and timing. |
| [`src/desktop/capture.rs`](../src/desktop/capture.rs) | Save contact sheets and frame images and schedule seek previews. |
| [`src/desktop/card/deep.rs`](../src/desktop/card/deep.rs) | Upload native RGBA16 without constructing an intermediate RGB bitmap. |
| [`src/desktop/card/direct.rs`](../src/desktop/card/direct.rs) | Draw leased NV12 and P010 surfaces through the existing colour shader. |
| [`src/desktop/card/direct3d11/playback.rs`](../src/desktop/card/direct3d11/playback.rs) | Compare actual D3D11 presentation and readback on a Windows GPU. |
| [`src/desktop/card/direct3d11/shared/tests.rs`](../src/desktop/card/direct3d11/shared/tests.rs) | Exercise layout checks and the keyed mutex protocol without a GPU. |
| [`src/desktop/card/direct3d11/shared.rs`](../src/desktop/card/direct3d11/shared.rs) | Borrow D3D11 NV12 and P010 textures without mapping their pixels. |
| [`src/desktop/card/direct3d11.rs`](../src/desktop/card/direct3d11.rs) | Render local uploads and shared decoder textures on SDL's D3D11 device. |
| [`src/desktop/card/direct3d9.rs`](../src/desktop/card/direct3d9.rs) | Direct3D 9, which SDL prefers on Windows. |
| [`src/desktop/card/opengl/bindings.rs`](../src/desktop/card/opengl/bindings.rs) | Load OpenGL functions and configure 2D textures for uploads and EGL imports. |
| [`src/desktop/card/opengl/dma.rs`](../src/desktop/card/opengl/dma.rs) | Borrow VA-API DMA-BUF planes as ordinary OpenGL textures through EGL. |
| [`src/desktop/card/opengl.rs`](../src/desktop/card/opengl.rs) | OpenGL 2 or later. |
| [`src/desktop/card.rs`](../src/desktop/card.rs) | Colours that SDL cannot convert, such as high dynamic range, are converted by a program on the graphics card. |
| [`src/desktop/cascade.rs`](../src/desktop/cascade.rs) | Navigation shared by menu titles and one level of direct choices. |
| [`src/desktop/choices.rs`](../src/desktop/choices.rs) | Give each value a stable action and show which one is in effect. |
| [`src/desktop/commands/guard.rs`](../src/desktop/commands/guard.rs) | Ignore old hits after a keyboard shortcut or drop has changed menus. |
| [`src/desktop/commands/playback.rs`](../src/desktop/commands/playback.rs) | Network, caption, window and transport commands. |
| [`src/desktop/commands/routing.rs`](../src/desktop/commands/routing.rs) | Route desktop commands and keep popup selection in sync. |
| [`src/desktop/commands.rs`](../src/desktop/commands.rs) | Apply a desktop action and keep menu state in sync. |
| [`src/desktop/compare.rs`](../src/desktop/compare.rs) | A second worker shares the primary media clock. |
| [`src/desktop/decoder/tests.rs`](../src/desktop/decoder/tests.rs) | Prove that grants end, queued opens are replaced and isolation returns. |
| [`src/desktop/decoder.rs`](../src/desktop/decoder.rs) | Scope hardware decoding consent to the foreground file or this session. |
| [`src/desktop/deinterlace.rs`](../src/desktop/deinterlace.rs) | Display-only filter. |
| [`src/desktop/diagnostics/log.rs`](../src/desktop/diagnostics/log.rs) | Send only allow-listed operation and phase names to a bounded local log. |
| [`src/desktop/diagnostics.rs`](../src/desktop/diagnostics.rs) | Open a local folder without blocking playback on a file manager. |
| [`src/desktop/dials/pill.rs`](../src/desktop/dials/pill.rs) | Animate only a deliberate pointer choice. |
| [`src/desktop/dials/tests.rs`](../src/desktop/dials/tests.rs) | Menu hit areas, dial focus and equalizer interactions. |
| [`src/desktop/dials.rs`](../src/desktop/dials.rs) | Sliders and switches of the menus: what they stand for, and how the mouse, the wheel and the keys move them. |
| [`src/desktop/editor.rs`](../src/desktop/editor.rs) | Single-line UTF-8 editing shared by addresses, search and save dialogs. |
| [`src/desktop/events/driver/redraw_tests.rs`](../src/desktop/events/driver/redraw_tests.rs) | Drive the real SDL loop with a quiet window, input, resets and decoded video. |
| [`src/desktop/events/driver.rs`](../src/desktop/events/driver.rs) | Pace the SDL loop and recover the active surface after display resets. |
| [`src/desktop/events/keyboard.rs`](../src/desktop/events/keyboard.rs) | Resolve keyboard commands against the current input owner. |
| [`src/desktop/events/lifecycle.rs`](../src/desktop/events/lifecycle.rs) | Keep startup, display changes and event pacing on the SDL thread. |
| [`src/desktop/events/pacing.rs`](../src/desktop/events/pacing.rs) | Wake the event thread at the next display timestamp, including VFR video. |
| [`src/desktop/events/redraw.rs`](../src/desktop/events/redraw.rs) | Select visible changes independently of playback and input polling. |
| [`src/desktop/events/tests/command_search.rs`](../src/desktop/events/tests/command_search.rs) | Drive the actual command dialog through SDL's text, key and click paths. |
| [`src/desktop/events/tests.rs`](../src/desktop/events/tests.rs) | Check text input ownership and click confirmation. |
| [`src/desktop/events.rs`](../src/desktop/events.rs) | Drive playback, window events and frame pacing on the SDL thread. |
| [`src/desktop/exercise/display.rs`](../src/desktop/exercise/display.rs) | Check layouts, fullscreen controls, menu hit targets and overlays. |
| [`src/desktop/exercise/input.rs`](../src/desktop/exercise/input.rs) | Activate a drawn control through the same hit test used for clicks. |
| [`src/desktop/exercise/rows.rs`](../src/desktop/exercise/rows.rs) | Verify painted selection and pointer targets at both edges of choice rows. |
| [`src/desktop/exercise/slides.rs`](../src/desktop/exercise/slides.rs) | Exercise the image timer and ordinary seeking in a mixed queue. |
| [`src/desktop/exercise/snapshot.rs`](../src/desktop/exercise/snapshot.rs) | Render the documentation screenshot through SDL using a chosen sample. |
| [`src/desktop/exercise/soundtracks.rs`](../src/desktop/exercise/soundtracks.rs) | Exercise audio delay, pause, crossfades and live track changes. |
| [`src/desktop/exercise/sparse.rs`](../src/desktop/exercise/sparse.rs) | Seek across the four GiB boundary in sparse audio and video files. |
| [`src/desktop/exercise.rs`](../src/desktop/exercise.rs) | Exercise interactive desktop controls under the dummy SDL drivers. |
| [`src/desktop/files/profile.rs`](../src/desktop/files/profile.rs) | Validate a whole profile document before publishing any of its records. |
| [`src/desktop/files/tests.rs`](../src/desktop/files/tests.rs) | Check that profile errors never authorize destructive migrations. |
| [`src/desktop/files.rs`](../src/desktop/files.rs) | Open file dialogs and persist settings, recent files and playlists. |
| [`src/desktop/focus.rs`](../src/desktop/focus.rs) | Focus the controls of the visible surface and preserve main-window focus. |
| [`src/desktop/gallery/draw.rs`](../src/desktop/gallery/draw.rs) | Draw one bounded page and publish only the controls visible over it. |
| [`src/desktop/gallery/tests.rs`](../src/desktop/gallery/tests.rs) | Check page ownership, navigation, filtering and real desktop selection. |
| [`src/desktop/gallery.rs`](../src/desktop/gallery.rs) | Browse a local photo folder without blocking playback or replacing a queue. |
| [`src/desktop/health.rs`](../src/desktop/health.rs) | Bounded, path-free UI heartbeat and retry of unacknowledged worker events. |
| [`src/desktop/help.rs`](../src/desktop/help.rs) | Route Help menu commands and manual tab events on the desktop thread. |
| [`src/desktop/icon.rs`](../src/desktop/icon.rs) | Decode the embedded orange Bear Player mark with transparent rounded corners. |
| [`src/desktop/integration/protocol.rs`](../src/desktop/integration/protocol.rs) | Media commands and playback state exchanged with the desktop. |
| [`src/desktop/integration.rs`](../src/desktop/integration.rs) | Dispatch desktop media commands and publish playback state. |
| [`src/desktop/job.rs`](../src/desktop/job.rs) | Publish a single desktop result before waking the SDL thread. |
| [`src/desktop/keys/catalog.rs`](../src/desktop/keys/catalog.rs) | A single source for shortcut dispatch, menu labels and offline Help. |
| [`src/desktop/keys.rs`](../src/desktop/keys.rs) | What the keys and the picture under the mouse do. |
| [`src/desktop/library/confirm.rs`](../src/desktop/library/confirm.rs) | One decision for all affected queues, including asynchronous saves. |
| [`src/desktop/library/edits.rs`](../src/desktop/library/edits.rs) | Bounded per-queue undo, redo and reopening a recently closed tab. |
| [`src/desktop/library/lists.rs`](../src/desktop/library/lists.rs) | Read and write named queues and bookmarks on the storage worker. |
| [`src/desktop/library/queue_tests.rs`](../src/desktop/library/queue_tests.rs) | Exercise queue tabs, side menus, bookmark history and unsaved exits. |
| [`src/desktop/library/watch/linux.rs`](../src/desktop/library/watch/linux.rs) | Wait on a one-shot inotify watch and the read end of a cancellation pipe. |
| [`src/desktop/library/watch/windows.rs`](../src/desktop/library/watch/windows.rs) | Wake on a direct child's filename change or a manual cancellation event. |
| [`src/desktop/library/watch.rs`](../src/desktop/library/watch.rs) | Watch the current directory off the event thread and deliver ordered snapshots. |
| [`src/desktop/library.rs`](../src/desktop/library.rs) | Manage queue tabs, filters, saved lists and bookmarks. |
| [`src/desktop/linux/bus.rs`](../src/desktop/linux/bus.rs) | Drive MPRIS notifications and track changes of desktop tray ownership. |
| [`src/desktop/linux/desk.rs`](../src/desktop/linux/desk.rs) | Share playback state and queued commands between the SDL and D-Bus threads. |
| [`src/desktop/linux.rs`](../src/desktop/linux.rs) | Media keys, the controls of the desktop (MPRIS) and the tray icon, all over D-Bus. |
| [`src/desktop/look/icons/geometry.rs`](../src/desktop/look/icons/geometry.rs) | Logical paths shared by icon painting and stroke coverage tests. |
| [`src/desktop/look/icons/stroke.rs`](../src/desktop/look/icons/stroke.rs) | Cache pixel coverage, leaving theme and pressed-state ink to draw time. |
| [`src/desktop/look/icons.rs`](../src/desktop/look/icons.rs) | Draw 16 px controls in current text ink and fill transport symbols. |
| [`src/desktop/look/system.rs`](../src/desktop/look/system.rs) | Cache the system appearance and poll for changes off the SDL thread. |
| [`src/desktop/look/title_bar.rs`](../src/desktop/look/title_bar.rs) | Match the native frame to the applied palette, independently of video overlays. |
| [`src/desktop/look/tokens.rs`](../src/desktop/look/tokens.rs) | Bear Design v1. |
| [`src/desktop/look/windows.rs`](../src/desktop/look/windows.rs) | Read Windows appearance settings and request a native light or dark frame. |
| [`src/desktop/look.rs`](../src/desktop/look.rs) | Colours and controls of the interface. |
| [`src/desktop/manual.rs`](../src/desktop/manual.rs) | Navigation and search for the embedded offline manual. |
| [`src/desktop/mend/activity.rs`](../src/desktop/mend/activity.rs) | Retain per-file repair reports in the session without changing playback. |
| [`src/desktop/mend/coordinator.rs`](../src/desktop/mend/coordinator.rs) | The event loop owns all transitions, including advancing to the next file. |
| [`src/desktop/mend/tests.rs`](../src/desktop/mend/tests.rs) | Exercise repair transitions without relying on a decoder or live files. |
| [`src/desktop/mend.rs`](../src/desktop/mend.rs) | Repair of a damaged movie, on a thread of its own. |
| [`src/desktop/mod.rs`](../src/desktop/mod.rs) | Own desktop state, queue operations and file selection for the player. |
| [`src/desktop/modal.rs`](../src/desktop/modal.rs) | Windows runs a nested message loop while a window is being moved or sized. |
| [`src/desktop/mpris_tests.rs`](../src/desktop/mpris_tests.rs) | Exercise MPRIS and tray callbacks without a desktop bus. |
| [`src/desktop/palette/availability.rs`](../src/desktop/palette/availability.rs) | Reflect command prerequisites before offering a keyboard or click target. |
| [`src/desktop/palette/tests.rs`](../src/desktop/palette/tests.rs) | The field, pointer list and Enter follow the same live command order. |
| [`src/desktop/palette.rs`](../src/desktop/palette.rs) | Resolve a search result back to the live menu that offered it. |
| [`src/desktop/picker.rs`](../src/desktop/picker.rs) | Capture dialog intent and apply its asynchronous reply once. |
| [`src/desktop/picture/parity.rs`](../src/desktop/picture/parity.rs) | Compare the graphics card and CPU on identical blocks, layouts and transforms. |
| [`src/desktop/picture/photo.rs`](../src/desktop/picture/photo.rs) | Magnify image files in the viewport and blend their alpha for display. |
| [`src/desktop/picture/pixels.rs`](../src/desktop/picture/pixels.rs) | Prepare RGB display frames with rotation, tone and transparency. |
| [`src/desktop/picture.rs`](../src/desktop/picture.rs) | Apply picture geometry, tone controls and display conversions. |
| [`src/desktop/playing.rs`](../src/desktop/playing.rs) | Sync loaded tracks, playback position and a growing media file. |
| [`src/desktop/playlist.rs`](../src/desktop/playlist.rs) | Keep playlist addresses outside the playback queue until the user chooses. |
| [`src/desktop/pointer.rs`](../src/desktop/pointer.rs) | Dispatch transport keys, hit tests, dragging and volume feedback. |
| [`src/desktop/preferences/input.rs`](../src/desktop/preferences/input.rs) | Search commands, aliases and labels without leaving the current draft. |
| [`src/desktop/preferences/keys.rs`](../src/desktop/preferences/keys.rs) | Add a keyboard alias without replacing a built-in or file binding. |
| [`src/desktop/preferences/store.rs`](../src/desktop/preferences/store.rs) | Validate complete profiles and publish drafts only after the write reply. |
| [`src/desktop/preferences/tests.rs`](../src/desktop/preferences/tests.rs) | Check that editing and shortcut capture stay private until Apply. |
| [`src/desktop/preferences/toolbar.rs`](../src/desktop/preferences/toolbar.rs) | Customize the transport without hiding the primary playback control. |
| [`src/desktop/preferences/values.rs`](../src/desktop/preferences/values.rs) | Direct values shared by typed, keyboard and pointer selections. |
| [`src/desktop/preferences.rs`](../src/desktop/preferences.rs) | One staged preferences model. |
| [`src/desktop/preload.rs`](../src/desktop/preload.rs) | Warm the two neighbouring local photographs after navigation settles. |
| [`src/desktop/restless/focus.rs`](../src/desktop/restless/focus.rs) | Regain focus after menu clicks and regular display and audio changes. |
| [`src/desktop/restless/gestures.rs`](../src/desktop/restless/gestures.rs) | Seeded mouse, menu, keyboard and focus-switching exercises. |
| [`src/desktop/restless/rows.rs`](../src/desktop/restless/rows.rs) | Locate the exact quit or discard action a stress-test snapshot can authorize. |
| [`src/desktop/restless.rs`](../src/desktop/restless.rs) | Uses the window like somebody in a hurry: opens menus, moves over others, chooses at random, loses the mouse button to another program and comes back. |
| [`src/desktop/scroll.rs`](../src/desktop/scroll.rs) | Move queue, details and popup scroll thumbs using the painted geometry. |
| [`src/desktop/segment/avi.rs`](../src/desktop/segment/avi.rs) | Mux uncompressed 24-bit DIB pictures with interleaved 16-bit PCM. |
| [`src/desktop/segment/exact.rs`](../src/desktop/segment/exact.rs) | Copy complete sample frames in PCM WAV or intact Y4M pictures. |
| [`src/desktop/segment/render.rs`](../src/desktop/segment/render.rs) | Render clips from the ordinary isolated RGB and stereo sample streams. |
| [`src/desktop/segment/tests.rs`](../src/desktop/segment/tests.rs) | Verify exact cutting, container round trips and cleanup after cancellation. |
| [`src/desktop/segment.rs`](../src/desktop/segment.rs) | Export the A–B loop beside its source on one cancellable worker. |
| [`src/desktop/selection.rs`](../src/desktop/selection.rs) | Keep queue selection independent of playback, including duplicate paths. |
| [`src/desktop/sequence.rs`](../src/desktop/sequence.rs) | Choose the next track and apply queue edits without losing playback. |
| [`src/desktop/session/journal.rs`](../src/desktop/session/journal.rs) | Keep crash recovery separate from Recent, with one writer per profile. |
| [`src/desktop/session/snapshot.rs`](../src/desktop/session/snapshot.rs) | Bound the saved queue and keep only local paths in session recovery. |
| [`src/desktop/session/tests.rs`](../src/desktop/session/tests.rs) | Recover without applying stale results, crossing windows or leaking URLs. |
| [`src/desktop/session.rs`](../src/desktop/session.rs) | Offer the last interrupted local queue only after an explicit opt-in. |
| [`src/desktop/sidecars.rs`](../src/desktop/sidecars.rs) | A slow directory should not stop the event loop, or a manually opened track. |
| [`src/desktop/signature.rs`](../src/desktop/signature.rs) | The signed list of the installers of a release. |
| [`src/desktop/slideshow.rs`](../src/desktop/slideshow.rs) | Map still-image controls to the slideshow clock on the event thread. |
| [`src/desktop/soak/dense.rs`](../src/desktop/soak/dense.rs) | Write and verify dense, moving Y4M files with per-frame index markers. |
| [`src/desktop/soak/display.rs`](../src/desktop/soak/display.rs) | Shared SDL setup and playback clock for long-running movie tests. |
| [`src/desktop/soak/mixed.rs`](../src/desktop/soak/mixed.rs) | Exercise rapid replacement, sound changes and mixed playback over time. |
| [`src/desktop/soak.rs`](../src/desktop/soak.rs) | Optional long-running playback, display and large-file checks with SDL. |
| [`src/desktop/sound.rs`](../src/desktop/sound.rs) | Audition audio changes during playback and roll them back on dismissal. |
| [`src/desktop/storage/import.rs`](../src/desktop/storage/import.rs) | Read a dropped or opened batch in the original order before queue review. |
| [`src/desktop/storage/tests.rs`](../src/desktop/storage/tests.rs) | Deterministic back pressure and cancellation checks without real disk stalls. |
| [`src/desktop/storage.rs`](../src/desktop/storage.rs) | Ordered desktop I/O. |
| [`src/desktop/tiles.rs`](../src/desktop/tiles.rs) | Refine the visible portion of a large photograph after panning stops. |
| [`src/desktop/updates/config.rs`](../src/desktop/updates/config.rs) | Release identity and common error type for update checks. |
| [`src/desktop/updates/delivery.rs`](../src/desktop/updates/delivery.rs) | Treat an unrecognised or relocated binary as a standalone copy. |
| [`src/desktop/updates/manifest.rs`](../src/desktop/updates/manifest.rs) | The public checksum file, signed update list and GitHub metadata must all refer to the same installer and the same release. |
| [`src/desktop/updates/transfer.rs`](../src/desktop/updates/transfer.rs) | A request has its own channel, cancellation flag and transfer counter. |
| [`src/desktop/updates.rs`](../src/desktop/updates.rs) | Only the public Bear Player repository may supply updates. |
| [`src/desktop/upnp/fixture.rs`](../src/desktop/upnp/fixture.rs) | Loopback media server for the desktop browser integration test. |
| [`src/desktop/upnp.rs`](../src/desktop/upnp.rs) | UPnP AV control point, IPv4 SSDP + ContentDirectory Browse. |
| [`src/desktop/view/command_dialog.rs`](../src/desktop/view/command_dialog.rs) | Put the command filter and results in a stable, keyboard-first dialog. |
| [`src/desktop/view/controls/details.rs`](../src/desktop/view/controls/details.rs) | File detail rows, headings, scrolling and empty states. |
| [`src/desktop/view/controls/transport.rs`](../src/desktop/view/controls/transport.rs) | Seek and volume tracks and the fullscreen transport controls. |
| [`src/desktop/view/controls.rs`](../src/desktop/view/controls.rs) | Draw the transport, volume indicators, menus and detail widgets. |
| [`src/desktop/view/deep.rs`](../src/desktop/view/deep.rs) | Prefer native photo texture uploads where the renderer supports them. |
| [`src/desktop/view/defaults.rs`](../src/desktop/view/defaults.rs) | File associations are staged until the user submits a nonempty selection. |
| [`src/desktop/view/dialog.rs`](../src/desktop/view/dialog.rs) | Keep form actions and cancellation visible when the body scrolls. |
| [`src/desktop/view/direct.rs`](../src/desktop/view/direct.rs) | Reuse a shared GPU surface across redraws and while waiting for a seek. |
| [`src/desktop/view/feedback.rs`](../src/desktop/view/feedback.rs) | Terminal status has a sign as well as a color and never decides retry. |
| [`src/desktop/view/field.rs`](../src/desktop/view/field.rs) | Lay out a clipped single-line field and its exact pointer boundaries. |
| [`src/desktop/view/flyout.rs`](../src/desktop/view/flyout.rs) | Place a single child menu against its parent and scroll the two separately. |
| [`src/desktop/view/guide.rs`](../src/desktop/view/guide.rs) | Show the help tab beside the playing file, with its own text and scroll. |
| [`src/desktop/view/labels.rs`](../src/desktop/view/labels.rs) | Menu row data and text layout shared by menu builders and views. |
| [`src/desktop/view/menus/decoder.rs`](../src/desktop/view/menus/decoder.rs) | Offer a temporary decoder choice without changing GPU colour conversion. |
| [`src/desktop/view/menus/help.rs`](../src/desktop/view/menus/help.rs) | In-app help, playback diagnostics and manual update controls. |
| [`src/desktop/view/menus/lists.rs`](../src/desktop/view/menus/lists.rs) | Build queue, playback and recovery menus. |
| [`src/desktop/view/menus/repair.rs`](../src/desktop/view/menus/repair.rs) | Per-recording repair commands in File → This file. |
| [`src/desktop/view/menus/search.rs`](../src/desktop/view/menus/search.rs) | Index menu commands without walking media, devices, saved paths or cues. |
| [`src/desktop/view/menus/tracks.rs`](../src/desktop/view/menus/tracks.rs) | Audio and caption tracks, output devices and disc chapters. |
| [`src/desktop/view/menus.rs`](../src/desktop/view/menus.rs) | Build each popup's rows without depending on menu placement or scrolling. |
| [`src/desktop/view/navigator.rs`](../src/desktop/view/navigator.rs) | Overview of the visible region during still-image magnification. |
| [`src/desktop/view/panel/graph.rs`](../src/desktop/view/panel/graph.rs) | Draw the equalizer axes, live levels, curve and band markers. |
| [`src/desktop/view/panel/switch.rs`](../src/desktop/view/panel/switch.rs) | Measure switch options and animate the selection inside their hit areas. |
| [`src/desktop/view/panel.rs`](../src/desktop/view/panel.rs) | Switches and sliders, and the panel for the sound. |
| [`src/desktop/view/preferences_dialog.rs`](../src/desktop/view/preferences_dialog.rs) | Search and edit one draft. |
| [`src/desktop/view/present/facts.rs`](../src/desktop/view/present/facts.rs) | Give mutable status facts destinations and keep version last. |
| [`src/desktop/view/present/film.rs`](../src/desktop/view/present/film.rs) | Draw the viewport, thumbnails and interactive DVD menus. |
| [`src/desktop/view/present/header.rs`](../src/desktop/view/present/header.rs) | Window and fullscreen menu headings and their click targets. |
| [`src/desktop/view/present/tests.rs`](../src/desktop/view/present/tests.rs) | Validate panel sizing, build identification and modal visibility. |
| [`src/desktop/view/present.rs`](../src/desktop/view/present.rs) | Compose the frame and publish the hit targets for the next input pass. |
| [`src/desktop/view/preview.rs`](../src/desktop/view/preview.rs) | Place both decodes of the same HEVC frame at equal scale. |
| [`src/desktop/view/queue.rs`](../src/desktop/view/queue.rs) | The queue: its title row with what can be done to it, and its files. |
| [`src/desktop/view/reference.rs`](../src/desktop/view/reference.rs) | Render comparison images once per frame and clip each half independently. |
| [`src/desktop/view/seek.rs`](../src/desktop/view/seek.rs) | Check the picture on screen between a timeline click and decoding. |
| [`src/desktop/view/stage/audio.rs`](../src/desktop/view/stage/audio.rs) | Album art, metadata and waveform for audio-only playback. |
| [`src/desktop/view/stage/inspector.rs`](../src/desktop/view/stage/inspector.rs) | Decoder inspection captions, cropped macroblock grid and motion arrows. |
| [`src/desktop/view/stage.rs`](../src/desktop/view/stage.rs) | Draw video, captions and the decoder inspector in the film viewport. |
| [`src/desktop/view/start.rs`](../src/desktop/view/start.rs) | The start page shares the Recent permission and queue command paths. |
| [`src/desktop/view/still.rs`](../src/desktop/view/still.rs) | Draw the still-image interval in place of the playback timeline. |
| [`src/desktop/view/style.rs`](../src/desktop/view/style.rs) | Preview text captions on the current frame before committing their style. |
| [`src/desktop/view/tabs.rs`](../src/desktop/view/tabs.rs) | Show open queues directly. |
| [`src/desktop/view/toolbar.rs`](../src/desktop/view/toolbar.rs) | Lay out enabled transport buttons without leaving inactive hit targets. |
| [`src/desktop/view/tooltip.rs`](../src/desktop/view/tooltip.rs) | Delay and resolve hints from the current targets and current key bindings. |
| [`src/desktop/view/transitions.rs`](../src/desktop/view/transitions.rs) | Retain at most one outgoing SDL texture during a timed slideshow. |
| [`src/desktop/view.rs`](../src/desktop/view.rs) | Share rendering state, geometry and text measurements between desktop views. |
| [`src/desktop/viewer.rs`](../src/desktop/viewer.rs) | Image-specific commands, page navigation and camera information. |
| [`src/desktop/window.rs`](../src/desktop/window.rs) | Remember normal window geometry separately from media and private history. |
| [`src/desktop/windows.rs`](../src/desktop/windows.rs) | A hidden top-level window receives tray callbacks and the shell's TaskbarCreated broadcast. |
| [`src/desktop/zoom.rs`](../src/desktop/zoom.rs) | The size of the interface. |
| [`src/details/audio.rs`](../src/details/audio.rs) | Describe audio formats, sample rates and speaker layouts. |
| [`src/details/loose.rs`](../src/details/loose.rs) | Describe media outside the demuxer including pictures and elementary streams. |
| [`src/details/tags.rs`](../src/details/tags.rs) | Read tags and codec identifiers from standalone media files. |
| [`src/details/tracks.rs`](../src/details/tracks.rs) | Build the Details sections from a parsed container and its tracks. |
| [`src/details/video.rs`](../src/details/video.rs) | Identify stream profiles and levels from video headers. |
| [`src/details.rs`](../src/details.rs) | What a file is and what made it, for display. |
| [`src/dsp/ear.rs`](../src/dsp/ear.rs) | How loud the sound is around each frequency, for the equalizer. |
| [`src/dsp/settings.rs`](../src/dsp/settings.rs) | Save the adjustable audio controls independently of decoder and meter state. |
| [`src/dsp/spectrum.rs`](../src/dsp/spectrum.rs) | Shared units for the equalizer and the spectrum display. |
| [`src/dsp/tests.rs`](../src/dsp/tests.rs) | Verify routing, filter response, loudness and time stretching. |
| [`src/dsp.rs`](../src/dsp.rs) | Process each channel independently at the output sample rate. |
| [`src/dts/bits.rs`](../src/dts/bits.rs) | Prefix codes and number formats of DTS on top of the shared bit reader. |
| [`src/dts/core/decoding.rs`](../src/dts/core/decoding.rs) | Decode the core and its embedded channel extensions. |
| [`src/dts/core/extension.rs`](../src/dts/core/extension.rs) | Add rear and extension speakers or residual sample precision to a core. |
| [`src/dts/core/frame.rs`](../src/dts/core/frame.rs) | Read each channel set and its subframes in the transmitted order. |
| [`src/dts/core/tests.rs`](../src/dts/core/tests.rs) | Check channel layouts and extension synchronization. |
| [`src/dts/core/wide.rs`](../src/dts/core/wide.rs) | DTS X96 upper-frequency sets, quantizers and subframe synchronization. |
| [`src/dts/core.rs`](../src/dts/core.rs) | The core: up to five full channels and a low frequency channel, and its extensions for more channels (XCH, XXCH), bits (XBR) and bands (X96). |
| [`src/dts/express/grid.rs`](../src/dts/express/grid.rs) | Read residual grids and reconstruct each pair of frequency bands. |
| [`src/dts/express/payload.rs`](../src/dts/express/payload.rs) | Decode low-bitrate frame setup, residual chunks and tonal groups. |
| [`src/dts/express/synthesis.rs`](../src/dts/express/synthesis.rs) | Apply the envelope and prediction, then synthesize PCM channel samples. |
| [`src/dts/express.rs`](../src/dts/express.rs) | DTS Express, the low bit rate coder: tones, a residual in 32 bands of 128 samples and a coded low frequency channel. |
| [`src/dts/lossless/channels.rs`](../src/dts/lossless/channels.rs) | Restore and combine lossless channel sets. |
| [`src/dts/lossless/layout.rs`](../src/dts/lossless/layout.rs) | DTS-HD lossless frame, speaker placement and band coding parameters. |
| [`src/dts/lossless/reconstruct.rs`](../src/dts/lossless/reconstruct.rs) | Invert DTS-HD prediction and combine the reconstructed frequency bands. |
| [`src/dts/lossless.rs`](../src/dts/lossless.rs) | The lossless extension of DTS-HD Master Audio. |
| [`src/dts/mod.rs`](../src/dts/mod.rs) | DTS and DTS-HD, ETSI TS 102 114. |
| [`src/dts/substream.rs`](../src/dts/substream.rs) | The extension substream of DTS-HD: which components a frame has and where. |
| [`src/dts/synth.rs`](../src/dts/synth.rs) | Filter banks of the core. |
| [`src/dts/tables.rs`](../src/dts/tables.rs) | Numeric tables of ETSI TS 102 114. |
| [`src/dts/tests.rs`](../src/dts/tests.rs) | DTS stream layout, differential checks and extension tests. |
| [`src/dvd/buttons.rs`](../src/dvd/buttons.rs) | Resolve DVD menu commands and highlight regions without activating them. |
| [`src/dvd/disc.rs`](../src/dvd/disc.rs) | Read title VOB files as a single seekable sequence of selected sectors. |
| [`src/dvd/registers.rs`](../src/dvd/registers.rs) | Evaluate bounded DVD virtual machine commands against trial registers. |
| [`src/dvd/tests.rs`](../src/dvd/tests.rs) | Check DVD navigation limits and conditional jumps. |
| [`src/dvd/title.rs`](../src/dvd/title.rs) | Translate program chains and angle blocks into ordered playback ranges. |
| [`src/dvd.rs`](../src/dvd.rs) | Linear DVD-Video titles. |
| [`src/engine/direct.rs`](../src/engine/direct.rs) | Reserve at most two pending surface leases for local hardware playback. |
| [`src/engine/isolated/frames.rs`](../src/engine/isolated/frames.rs) | Bounded picture, timeline and PCM messages shared by both processes. |
| [`src/engine/isolated/parent.rs`](../src/engine/isolated/parent.rs) | Relay desktop commands to one decoder and keep its downloaded input alive. |
| [`src/engine/isolated/part_tests.rs`](../src/engine/isolated/part_tests.rs) | Check partial worker playback while the index grows. |
| [`src/engine/isolated/photo.rs`](../src/engine/isolated/photo.rs) | Carry opacity and original high-depth samples with each RGB picture. |
| [`src/engine/isolated/pixels.rs`](../src/engine/isolated/pixels.rs) | Validate pixel storage and exchange fixed-width block inspection data. |
| [`src/engine/isolated/process_tests.rs`](../src/engine/isolated/process_tests.rs) | Compare isolated playback with the local decoder on Linux. |
| [`src/engine/isolated/speed_tests.rs`](../src/engine/isolated/speed_tests.rs) | Measure frame throughput in process and across the worker boundary. |
| [`src/engine/isolated/tests.rs`](../src/engine/isolated/tests.rs) | Verify decoder message limits, validation and round trips. |
| [`src/engine/isolated/wire.rs`](../src/engine/isolated/wire.rs) | Bounded message framing, decoder requests and stream properties. |
| [`src/engine/isolated/worker.rs`](../src/engine/isolated/worker.rs) | Serve the read-only file supplied by the parent, one request at a time. |
| [`src/engine/isolated.rs`](../src/engine/isolated.rs) | Local file playback. |
| [`src/engine/metadata.rs`](../src/engine/metadata.rs) | Load covers, slides and sidecar metadata for playback and previews. |
| [`src/engine/pictures.rs`](../src/engine/pictures.rs) | Budget decoded pictures and advance their colour data together. |
| [`src/engine/playback.rs`](../src/engine/playback.rs) | Set up playback and run the local decoder on a single worker thread. |
| [`src/engine/producer.rs`](../src/engine/producer.rs) | Produce pictures and PCM for local playback and worker requests. |
| [`src/engine/slides.rs`](../src/engine/slides.rs) | Keep still-image timing independent of the decoder and video speed. |
| [`src/engine/slots.rs`](../src/engine/slots.rs) | Recycle bounded hardware surface leases independently of the decoder lock. |
| [`src/engine/startup.rs`](../src/engine/startup.rs) | Coalesce foreground opens and prepare adjacent stills off the SDL thread. |
| [`src/engine/state.rs`](../src/engine/state.rs) | State shared by playback, opening and decode workers. |
| [`src/engine/tests.rs`](../src/engine/tests.rs) | Exercise seeking, stalled playback and live streams. |
| [`src/engine/validation.rs`](../src/engine/validation.rs) | Validate decoded picture storage before either playback path presents it. |
| [`src/engine.rs`](../src/engine.rs) | SDL stays on the main thread. |
| [`src/ffv1/setup.rs`](../src/ffv1/setup.rs) | FFV1 setup headers and adaptive quantization tables. |
| [`src/ffv1/slice.rs`](../src/ffv1/slice.rs) | Decode the entropy-coded rows and reconstruct each independent FFV1 slice. |
| [`src/ffv1/tests.rs`](../src/ffv1/tests.rs) | FFV1 Golomb runs, context resets and checked slice recovery. |
| [`src/ffv1.rs`](../src/ffv1.rs) | FFV1 versions 0, 1 and 3, RFC 9043. |
| [`src/flac/stream.rs`](../src/flac/stream.rs) | Read indexed FLAC files, including length discovery and seeking. |
| [`src/flac/subframe.rs`](../src/flac/subframe.rs) | Decode one constant, verbatim, fixed or LPC subframe. |
| [`src/flac.rs`](../src/flac.rs) | RFC 9639. |
| [`src/font/charstrings.rs`](../src/font/charstrings.rs) | CFF Type 2 charstring interpreter for the caption rasterizer. |
| [`src/font/cmap.rs`](../src/font/cmap.rs) | Select Unicode mappings and resolve glyph indices without rasterizing. |
| [`src/font/composite.rs`](../src/font/composite.rs) | Interpret TrueType component transforms with shared depth and work bounds. |
| [`src/font/coverage.rs`](../src/font/coverage.rs) | Accumulate glyph edge coverage for one row of pixels. |
| [`src/font/data.rs`](../src/font/data.rs) | Read checked font table records and variable-width Compact Font Format indices. |
| [`src/font/outlines.rs`](../src/font/outlines.rs) | Trace and rasterize the line segments of a glyph. |
| [`src/font/tests.rs`](../src/font/tests.rs) | Check font parsing, layout and glyph rendering. |
| [`src/font.rs`](../src/font.rs) | Letters of TrueType and OpenType fonts. |
| [`src/generated/wmavoice_adaptive.rs`](../src/generated/wmavoice_adaptive.rs) | WMA Voice adaptive excitation. |
| [`src/generated/wmavoice_residual.rs`](../src/generated/wmavoice_residual.rs) | Calibrated WMA Voice residuals. |
| [`src/generated/wmavoice_tables.rs`](../src/generated/wmavoice_tables.rs) | WMA Voice spectral codebooks. |
| [`src/hardware/d3d11/readback.rs`](../src/hardware/d3d11/readback.rs) | Stage a hardware frame in CPU memory when sharing is unavailable. |
| [`src/hardware/d3d11/setup.rs`](../src/hardware/d3d11/setup.rs) | Choose the Direct3D video profile, configure a decoder and bind output views. |
| [`src/hardware/d3d11/shared.rs`](../src/hardware/d3d11/shared.rs) | Hand off an NV12 or P010 texture between the decoder and SDL devices. |
| [`src/hardware/d3d11.rs`](../src/hardware/d3d11.rs) | Decoding with Direct3D 11 on Windows. |
| [`src/hardware/direct.rs`](../src/hardware/direct.rs) | Keep decoder surfaces leased across presentation, redraws and captures. |
| [`src/hardware/mod.rs`](../src/hardware/mod.rs) | Decoding by the graphics card. |
| [`src/hardware/offers.rs`](../src/hardware/offers.rs) | Select direct or software presentation for a hardware video frame. |
| [`src/hardware/sharing/tests.rs`](../src/hardware/sharing/tests.rs) | Exercise the D3D11 transfer contract with no GPU or operating system calls. |
| [`src/hardware/sharing.rs`](../src/hardware/sharing.rs) | Direct3D texture layout, lifetime and key transitions. |
| [`src/hardware/sheet.rs`](../src/hardware/sheet.rs) | Unpack cropped hardware surfaces for native and converted picture delivery. |
| [`src/hardware/vaapi/export.rs`](../src/hardware/vaapi/export.rs) | Export synchronized, read-only VA-API NV12 surfaces as DRM PRIME 2. |
| [`src/hardware/vaapi/readback.rs`](../src/hardware/vaapi/readback.rs) | Wait for a decoded surface and copy its mapped image before releasing it. |
| [`src/hardware/vaapi.rs`](../src/hardware/vaapi.rs) | The Video Acceleration API of Linux. |
| [`src/hevc/cabac.rs`](../src/hevc/cabac.rs) | Context-adaptive binary arithmetic decoding, H.265 9.3.4.3. |
| [`src/hevc/canvas.rs`](../src/hevc/canvas.rs) | Allocate HEVC planes and share read handles with dependent pictures. |
| [`src/hevc/context.rs`](../src/hevc/context.rs) | HEVC normative initial probability parameters, ITU-T H.265 Tables 9-5 to 9-31. |
| [`src/hevc/decoding.rs`](../src/hevc/decoding.rs) | Decode HEVC coding tree blocks and publish finished rows to consumers. |
| [`src/hevc/evidence.rs`](../src/hevc/evidence.rs) | Check a proposed HEVC reconstruction against decoded picture hash SEI. |
| [`src/hevc/filter/deblock.rs`](../src/hevc/filter/deblock.rs) | Deblocking edge geometry and chroma sample updates. |
| [`src/hevc/filter/edges.rs`](../src/hevc/filter/edges.rs) | Apply deblocking across permitted slice boundaries. |
| [`src/hevc/filter/luma.rs`](../src/hevc/filter/luma.rs) | HEVC luma filtering with independent protection for exact samples. |
| [`src/hevc/filter/neighbours.rs`](../src/hevc/filter/neighbours.rs) | Identify contiguous runs of available taps at tile and slice boundaries. |
| [`src/hevc/filter/sao.rs`](../src/hevc/filter/sao.rs) | Sample adaptive offset for a row of HEVC coding tree blocks. |
| [`src/hevc/filter.rs`](../src/hevc/filter.rs) | Deblocking and sample adaptive offset, H.265 8.7. |
| [`src/hevc/hardware/dxva.rs`](../src/hevc/hardware/dxva.rs) | Pack DXVA picture parameters and reference lists. |
| [`src/hevc/hardware/va.rs`](../src/hevc/hardware/va.rs) | Pack VA picture and slice buffers in submission order. |
| [`src/hevc/hardware.rs`](../src/hevc/hardware.rs) | Description of pictures for decoding by a graphics card. |
| [`src/hevc/intra.rs`](../src/hevc/intra.rs) | Intra sample prediction, H.265 8.4.4.2. |
| [`src/hevc/mod.rs`](../src/hevc/mod.rs) | H.265 / HEVC base layer: Main, Main 10, Main 12 and the range extensions. |
| [`src/hevc/motion/candidates.rs`](../src/hevc/motion/candidates.rs) | Build temporal and spatial motion candidates in decoding order. |
| [`src/hevc/motion.rs`](../src/hevc/motion.rs) | Motion vector prediction and inter blocks, H.265 7.3.8.6 and 8.5.3. |
| [`src/hevc/packet.rs`](../src/hevc/packet.rs) | Parse HEVC decoder configuration records and length-prefixed samples. |
| [`src/hevc/params/scaling.rs`](../src/hevc/params/scaling.rs) | Build HEVC scaling matrices and diagonal scan orders. |
| [`src/hevc/params/sequence.rs`](../src/hevc/params/sequence.rs) | Parse HEVC sequence parameter sets, including range extensions. |
| [`src/hevc/params/slice.rs`](../src/hevc/params/slice.rs) | Keep slice references and independent header syntax in bitstream order. |
| [`src/hevc/params.rs`](../src/hevc/params.rs) | Sequence and picture parameter sets and slice segment headers, H.265 7.3. |
| [`src/hevc/predict.rs`](../src/hevc/predict.rs) | Inter sample prediction, H.265 8.5.3.3. |
| [`src/hevc/probe/bench.rs`](../src/hevc/probe/bench.rs) | Trial decoding for candidate HEVC parameter sets. |
| [`src/hevc/probe/metadata.rs`](../src/hevc/probe/metadata.rs) | Read the display size and colour signal from SPS data. |
| [`src/hevc/probe/profile.rs`](../src/hevc/probe/profile.rs) | Emit Main, Main 10 and range-extension profiles for recovered settings. |
| [`src/hevc/probe/tests.rs`](../src/hevc/probe/tests.rs) | Check the reconstructed HEVC parameter sets. |
| [`src/hevc/probe.rs`](../src/hevc/probe.rs) | Decode slices with parameters that are only assumed, to find the ones that a stream was made with after its parameter sets were lost. |
| [`src/hevc/residual/levels.rs`](../src/hevc/residual/levels.rs) | Decode coefficient levels, Rice adaptation and sign hiding. |
| [`src/hevc/residual.rs`](../src/hevc/residual.rs) | Transform coefficient syntax and scaling, H.265 7.3.8.11 and 8.6.3. |
| [`src/hevc/slices.rs`](../src/hevc/slices.rs) | Start a picture and bind slice references before direct or queued decoding. |
| [`src/hevc/stream.rs`](../src/hevc/stream.rs) | Manage HEVC decoder state, access units and picture output. |
| [`src/hevc/tests.rs`](../src/hevc/tests.rs) | HEVC packet boundaries, state transitions and canvas geometry. |
| [`src/hevc/transform.rs`](../src/hevc/transform.rs) | Inverse transforms, H.265 8.6.4. |
| [`src/hevc/unit/reconstruction.rs`](../src/hevc/unit/reconstruction.rs) | Walk the HEVC transform tree and reconstruct luma before its chroma planes. |
| [`src/hevc/unit/tests.rs`](../src/hevc/unit/tests.rs) | Verify the block order and chroma quantizer used by transform reconstruction. |
| [`src/hevc/unit.rs`](../src/hevc/unit.rs) | Coding quadtree, coding units and transform units, H.265 7.3.8. |
| [`src/hls.rs`](../src/hls.rs) | RFC 8216. |
| [`src/huffyuv/codes.rs`](../src/huffyuv/codes.rs) | Huffman code tables from a stream or from the fixed HuffYUV codebook. |
| [`src/huffyuv/header.rs`](../src/huffyuv/header.rs) | Select prediction modes, field order and sample layout. |
| [`src/huffyuv/tests.rs`](../src/huffyuv/tests.rs) | HuffYUV legacy header, planar layout and code table regressions. |
| [`src/huffyuv.rs`](../src/huffyuv.rs) | HuffYUV and FFVHUFF. |
| [`src/idct.rs`](../src/idct.rs) | Integer inverse 8 x 8 DCT shared by MPEG video and JPEG: 14-bit cosines, rows first with three extra bits, then columns. |
| [`src/images/gif.rs`](../src/images/gif.rs) | Composite GIF rectangles and dispose colour and opacity together. |
| [`src/images/raw.rs`](../src/images/raw.rs) | Decode packed, planar and interleaved raw video samples. |
| [`src/images.rs`](../src/images.rs) | Decode bitmap and compressed images into player frames. |
| [`src/index.rs`](../src/index.rs) | A cache miss always falls back to probing. |
| [`src/inflate.rs`](../src/inflate.rs) | RFC 1951. |
| [`src/inspection.rs`](../src/inspection.rs) | Describe decoded frames and block measurements without a playback dependency. |
| [`src/isolation/linux.rs`](../src/isolation/linux.rs) | Linux decoder process. |
| [`src/isolation/mod.rs`](../src/isolation/mod.rs) | A fresh copy of this executable per open file. |
| [`src/isolation/windows/launch.rs`](../src/isolation/windows/launch.rs) | Keep AppContainer attributes and child handles alive throughout process creation. |
| [`src/isolation/windows/native.rs`](../src/isolation/windows/native.rs) | Shared Win32 errors, UTF-16 strings and owned AppContainer identifiers. |
| [`src/isolation/windows/tests.rs`](../src/isolation/windows/tests.rs) | Native AppContainer launch, handle routing and teardown checks. |
| [`src/isolation/windows.rs`](../src/isolation/windows.rs) | A fresh least-privilege AppContainer for each local decoder. |
| [`src/isolation/windows_env.rs`](../src/isolation/windows_env.rs) | Build the Windows decoder's explicit UTF-16 environment block. |
| [`src/jpeg/picture.rs`](../src/jpeg/picture.rs) | Sampling, color and orientation of decoded JPEG planes. |
| [`src/jpeg/preview.rs`](../src/jpeg/preview.rs) | Reduce oversized JPEGs inside the block decoder before storing samples. |
| [`src/jpeg/region.rs`](../src/jpeg/region.rs) | Store only the JPEG coding units needed for a native-resolution crop. |
| [`src/jpeg/scan.rs`](../src/jpeg/scan.rs) | Sequential and progressive coefficient scans and restart handling. |
| [`src/jpeg/tests.rs`](../src/jpeg/tests.rs) | JPEG progressive scans and restart marker regressions. |
| [`src/jpeg.rs`](../src/jpeg.rs) | ITU T.81 sequential and progressive DCT with Huffman codes, and the Motion JPEG arrangements of AVI and QuickTime. |
| [`src/lib.rs`](../src/lib.rs) | Local media decoding, playback, repair and inspection for Bear Player. |
| [`src/main/devices.rs`](../src/main/devices.rs) | Exercise player-level device loss and recovery with SDL's dummy driver. |
| [`src/main/shortcuts.rs`](../src/main/shortcuts.rs) | Playback, queue navigation and audio shortcuts. |
| [`src/main/tests.rs`](../src/main/tests.rs) | Exercise transport commands and audio devices through dummy SDL drivers. |
| [`src/main/transport.rs`](../src/main/transport.rs) | Drive the audio queue, position and input controls on the SDL thread. |
| [`src/main/video.rs`](../src/main/video.rs) | Match video delivery to the current renderer and picture effects. |
| [`src/main/window.rs`](../src/main/window.rs) | Choose a video-capable renderer before opening the first file. |
| [`src/main.rs`](../src/main.rs) | Start the SDL desktop player and connect commands to its playback state. |
| [`src/mc.rs`](../src/mc.rs) | Motion compensation with filters of 8 taps, shared by VP8 and VP9. |
| [`src/mdct.rs`](../src/mdct.rs) | Modified discrete cosine transforms of any even length whose half factors into two, three and five. |
| [`src/mix.rs`](../src/mix.rs) | Stereo downmix shared by every codec. |
| [`src/movie/audio.rs`](../src/movie/audio.rs) | Place audio packets on the movie clock and decode sample ranges. |
| [`src/movie/gaps.rs`](../src/movie/gaps.rs) | Find missing intervals on the selected picture or sound clock. |
| [`src/movie/quick/adopt.rs`](../src/movie/quick/adopt.rs) | Validate packet mappings and move active playback onto an expanded index. |
| [`src/movie/quick/background.rs`](../src/movie/quick/background.rs) | Deliver the complete index before notifying the desktop. |
| [`src/movie/quick/comparison.rs`](../src/movie/quick/comparison.rs) | Compare timestamps and content of early and complete playback. |
| [`src/movie/quick/parity.rs`](../src/movie/quick/parity.rs) | Compare whole and partial playback with deterministic seeks and delayed indexing. |
| [`src/movie/quick.rs`](../src/movie/quick.rs) | Start of a film without reading all of the file first. |
| [`src/movie/tests.rs`](../src/movie/tests.rs) | Check partial movie naming and resuming pictures after gaps. |
| [`src/movie/tracks.rs`](../src/movie/tracks.rs) | Choose playable tracks and align video, audio, captions and chapters to one origin. |
| [`src/movie/video/jobs.rs`](../src/movie/video/jobs.rs) | Submit overlapping packet decodes and resume serial decoding after a failed job. |
| [`src/movie/video/setup.rs`](../src/movie/video/setup.rs) | Video display order, dimensions and initial decoder state. |
| [`src/movie/video.rs`](../src/movie/video.rs) | Decode packets in parallel and present pictures in display order. |
| [`src/movie.rs`](../src/movie.rs) | Playback of any container described by `demux`. |
| [`src/mp2.rs`](../src/mp2.rs) | Layer II. |
| [`src/mp3/spectral.rs`](../src/mp3/spectral.rs) | Read scalefactors and quantized coefficients in bit-reservoir order. |
| [`src/mp3/stereo.rs`](../src/mp3/stereo.rs) | Joint stereo above the final right-channel band in each short window. |
| [`src/mp3/synthesis.rs`](../src/mp3/synthesis.rs) | Layer III antialiasing, windowed transforms and the shared MPEG synthesis bank. |
| [`src/mp3/tests.rs`](../src/mp3/tests.rs) | Layer III granule boundaries, intensity scalefactors and reservoir fallback. |
| [`src/mp3.rs`](../src/mp3.rs) | MPEG-1/2/2.5 Layer III. |
| [`src/mpeg/headers.rs`](../src/mpeg/headers.rs) | Decode MPEG sequence and picture headers and apply size changes. |
| [`src/mpeg/indexed.rs`](../src/mpeg/indexed.rs) | Build and seek a display-order index for MPEG elementary streams. |
| [`src/mpeg/playback.rs`](../src/mpeg/playback.rs) | Submit MPEG access units and publish completed pictures in display order. |
| [`src/mpeg/prediction.rs`](../src/mpeg/prediction.rs) | Frame and field motion compensation, including half-sample positions. |
| [`src/mpeg/slice/coefficients.rs`](../src/mpeg/slice/coefficients.rs) | Decode MPEG block coefficients and add transformed samples to a plane. |
| [`src/mpeg/slice/motion.rs`](../src/mpeg/slice/motion.rs) | Apply one direction of frame, field or dual-prime prediction. |
| [`src/mpeg/slice.rs`](../src/mpeg/slice.rs) | Reconstruct and conceal MPEG macroblocks within a slice. |
| [`src/mpeg/tests.rs`](../src/mpeg/tests.rs) | MPEG picture order, recovery and interlaced decoding cases. |
| [`src/mpeg.rs`](../src/mpeg.rs) | ISO/IEC 11172-2 and 13818-2 (H.262) up to the 4:2:2 and High profiles without scalability. |
| [`src/mpeg4/h263/coefficients.rs`](../src/mpeg4/h263/coefficients.rs) | H.263 transform coefficients and advanced intra prediction. |
| [`src/mpeg4/h263/header.rs`](../src/mpeg4/h263/header.rs) | H.263 baseline, extended, Intel and Spark picture headers. |
| [`src/mpeg4/h263/preview.rs`](../src/mpeg4/h263/preview.rs) | Read and restore adjacent macroblock state for overlapped prediction. |
| [`src/mpeg4/h263.rs`](../src/mpeg4/h263.rs) | H.263 with the annexes of its later versions, and Sorenson Spark. |
| [`src/mpeg4/headers/encoder.rs`](../src/mpeg4/headers/encoder.rs) | Encoder signatures and decoder compatibility flags. |
| [`src/mpeg4/headers/layer.rs`](../src/mpeg4/headers/layer.rs) | Video object layer geometry, matrices and coding tools. |
| [`src/mpeg4/headers/picture.rs`](../src/mpeg4/headers/picture.rs) | Video object plane headers, timing and resynchronisation markers. |
| [`src/mpeg4/headers/tests.rs`](../src/mpeg4/headers/tests.rs) | Check layer and picture parsing, including state on incomplete bitstreams. |
| [`src/mpeg4/headers/trajectory.rs`](../src/mpeg4/headers/trajectory.rs) | Sprite displacement syntax and fixed-point motion geometry. |
| [`src/mpeg4/headers.rs`](../src/mpeg4/headers.rs) | Headers of MPEG-4 Part 2 streams, and what they tell about the encoder. |
| [`src/mpeg4/layer/coefficients.rs`](../src/mpeg4/layer/coefficients.rs) | Intra DC and AC prediction and inter residual reconstruction. |
| [`src/mpeg4/layer/partitions.rs`](../src/mpeg4/layer/partitions.rs) | Resynchronisation markers and data-partitioned macroblocks. |
| [`src/mpeg4/layer/vectors.rs`](../src/mpeg4/layer/vectors.rs) | Bidirectional and global motion vector derivation. |
| [`src/mpeg4/layer.rs`](../src/mpeg4/layer.rs) | Macroblocks of MPEG-4 Part 2, whole or in partitions. |
| [`src/mpeg4/mod.rs`](../src/mpeg4/mod.rs) | The family of video formats around H.263: MPEG-4 Part 2 (Xvid, DivX), H.263 with its later annexes, Sorenson Spark, and the MPEG-4 variants of Microsoft up to Windows Media Video 8. |
| [`src/mpeg4/motion/fields.rs`](../src/mpeg4/motion/fields.rs) | Prediction of luma and chroma for each interlaced field. |
| [`src/mpeg4/motion/filters.rs`](../src/mpeg4/motion/filters.rs) | Fractional motion filters for half, quarter and sixteenth samples. |
| [`src/mpeg4/motion/global.rs`](../src/mpeg4/motion/global.rs) | Affine sprite motion and global translation. |
| [`src/mpeg4/motion.rs`](../src/mpeg4/motion.rs) | Motion compensation: half and quarter sample filters, fields, overlapped blocks and global motion. |
| [`src/mpeg4/ms/coefficients.rs`](../src/mpeg4/ms/coefficients.rs) | Decode MS-MPEG4 blocks and predict DC from earlier samples. |
| [`src/mpeg4/ms/header.rs`](../src/mpeg4/ms/header.rs) | Picture configuration, header fields and slice counts for MS-MPEG4 and WMV. |
| [`src/mpeg4/ms/runs.rs`](../src/mpeg4/ms/runs.rs) | Microsoft run-level codes and explicit escape lengths. |
| [`src/mpeg4/ms/windows.rs`](../src/mpeg4/ms/windows.rs) | Windows macroblocks, vector selection and half-block transforms. |
| [`src/mpeg4/ms.rs`](../src/mpeg4/ms.rs) | Microsoft's variants: MS-MPEG4 1 to 3 and Windows Media Video 7 and 8. |
| [`src/mpeg4/predictors.rs`](../src/mpeg4/predictors.rs) | Per-block quantizers, neighbour access and predictor state. |
| [`src/mpeg4/reconstruct.rs`](../src/mpeg4/reconstruct.rs) | Picture reconstruction, filtering, concealment and presentation. |
| [`src/mpeg4/scan.rs`](../src/mpeg4/scan.rs) | Kinds of pictures by their first bytes, for containers that do not tell. |
| [`src/mpeg4/slices.rs`](../src/mpeg4/slices.rs) | Slice decoding, resynchronisation and padding detection. |
| [`src/mpeg4/tables.rs`](../src/mpeg4/tables.rs) | Numbers that the formats prescribe. |
| [`src/mpeg4/texture.rs`](../src/mpeg4/texture.rs) | Coefficients: their codes, prediction and scaling. |
| [`src/mpeg4/transform.rs`](../src/mpeg4/transform.rs) | Inverse transforms of the MPEG-4 family. |
| [`src/mpeg4/x8/coefficients.rs`](../src/mpeg4/x8/coefficients.rs) | Windows X8 run codes, quantization and scan order. |
| [`src/mpeg4/x8/edges.rs`](../src/mpeg4/x8/edges.rs) | Collect and extend edge pixels for directional WMV8 predictions. |
| [`src/mpeg4/x8.rs`](../src/mpeg4/x8.rs) | The other kind of intra pictures in Windows Media Video 8, whose blocks are predicted from the pixels around them. |
| [`src/network.rs`](../src/network.rs) | Open remote media and stream radio packets through bounded buffers. |
| [`src/opus/celt/allocation.rs`](../src/opus/celt/allocation.rs) | Decode coarse energies and allocate the CELT band budget. |
| [`src/opus/celt/shape.rs`](../src/opus/celt/shape.rs) | Decode pulse vectors and split large CELT partitions recursively. |
| [`src/opus/celt/spectrum.rs`](../src/opus/celt/spectrum.rs) | Preserve CELT folding sources and reconstruct per-band energies. |
| [`src/opus/celt/stereo.rs`](../src/opus/celt/stereo.rs) | Adjust CELT time resolution and reconstruct coupled stereo bands. |
| [`src/opus/celt/tests.rs`](../src/opus/celt/tests.rs) | CELT stereo terminal symbols and uncoded folding side effects. |
| [`src/opus/celt.rs`](../src/opus/celt.rs) | RFC 6716 sections 4.1, 4.3. |
| [`src/opus/framing.rs`](../src/opus/framing.rs) | RFC 6716 section 3.2. |
| [`src/opus/hybrid.rs`](../src/opus/hybrid.rs) | Route CELT-only frames and combine the SILK and CELT frequency bands. |
| [`src/opus/mod.rs`](../src/opus/mod.rs) | Decode Opus streams and assemble chained Ogg links for random access. |
| [`src/opus/model.rs`](../src/opus/model.rs) | RFC 6716 section 4.3 and Appendix A. |
| [`src/opus/silk/parameters.rs`](../src/opus/silk/parameters.rs) | RFC 6716 section 4.2. |
| [`src/opus/silk.rs`](../src/opus/silk.rs) | SILK channel state, subframe prediction and stereo reconstruction. |
| [`src/opus/tables/lsf.rs`](../src/opus/tables/lsf.rs) | SILK line spectral frequency codebooks and prediction weights. |
| [`src/opus/tables.rs`](../src/opus/tables.rs) | RFC 6716, section 4.2.7, numeric SILK codebooks and probability masses. |
| [`src/output.rs`](../src/output.rs) | Where the sound goes: a device, or nowhere at the same pace. |
| [`src/packets/tests.rs`](../src/packets/tests.rs) | Packet resynchronization, metadata and tag boundaries. |
| [`src/packets/window.rs`](../src/packets/window.rs) | Check a run of compatible audio frames across read boundaries. |
| [`src/packets.rs`](../src/packets.rs) | Self-framing sound: MPEG audio layers, ADTS and Dolby Digital. |
| [`src/pcm/adpcm.rs`](../src/pcm/adpcm.rs) | Block decoders for Microsoft ADPCM and the two IMA layouts. |
| [`src/pcm/container.rs`](../src/pcm/container.rs) | Parse RIFF, Wave64, AIFF and Sun audio containers. |
| [`src/pcm.rs`](../src/pcm.rs) | Uncompressed and ADPCM sound: WAVE, RF64, Wave64, AIFF, AIFF-C and Sun audio. |
| [`src/photos/animation.rs`](../src/photos/animation.rs) | Play large animations from a single frame window and a timing index. |
| [`src/photos/colors.rs`](../src/photos/colors.rs) | Embedded RGB profiles and camera exposure data for still photographs. |
| [`src/photos/jpeg.rs`](../src/photos/jpeg.rs) | Keep 12-bit JPEG samples through the same colour conversion as display. |
| [`src/photos/pages.rs`](../src/photos/pages.rs) | Browse TIFF directories and icon entries without decoding every page. |
| [`src/photos/raster.rs`](../src/photos/raster.rs) | Select a Windows icon or read a Targa raster, including RLE images. |
| [`src/photos/region.rs`](../src/photos/region.rs) | Address native photo pixels using the upright preview's coordinates. |
| [`src/photos/scanlines.rs`](../src/photos/scanlines.rs) | Build large PNG previews row by row and high-depth HEIF previews in strips. |
| [`src/photos/series.rs`](../src/photos/series.rs) | Decode WebP, HEIF, AVIF, PNG/APNG and TIFF, including timed canvases. |
| [`src/photos/xl.rs`](../src/photos/xl.rs) | Render JPEG XL keyframes with their native orientation and tick rate. |
| [`src/photos.rs`](../src/photos.rs) | Recognize standalone pictures before probing audio and video streams. |
| [`src/picture_digest.rs`](../src/picture_digest.rs) | Checksums of reconstructed planes for HEVC and VVC conformance. |
| [`src/pieces.rs`](../src/pieces.rs) | Present scattered track segments as one seekable stream. |
| [`src/planar.rs`](../src/planar.rs) | Decoded pictures held as planes of 16 bit samples, and their delivery. |
| [`src/playback_failure.rs`](../src/playback_failure.rs) | Keep retry policy independent of decoder and operating system wording. |
| [`src/png.rs`](../src/png.rs) | Verify PNG chunks and save RGB, transparent and high-precision frames. |
| [`src/pool/shared.rs`](../src/pool/shared.rs) | Synchronization and reusable scratch storage for decoder jobs. |
| [`src/pool/tests.rs`](../src/pool/tests.rs) | Check worker lifetimes, cancellation and row buffer ownership. |
| [`src/pool.rs`](../src/pool.rs) | Threads that decode pictures side by side. |
| [`src/qmf/noise/second.rs`](../src/qmf/noise/second.rs) | ISO/IEC 14496-3 SBR complex noise sequence, indices 256 through 511. |
| [`src/qmf/noise.rs`](../src/qmf/noise.rs) | ISO/IEC 14496-3 SBR complex noise sequence in decoder traversal order. |
| [`src/qmf.rs`](../src/qmf.rs) | Synthesis window and offset tables for quadrature mirror filtering. |
| [`src/range.rs`](../src/range.rs) | Boolean decoder of VP8 (RFC 6386 section 7) and VP9 (section 9.2). |
| [`src/repair/avc/pictures.rs`](../src/repair/avc/pictures.rs) | Refine reference counts, weighting, quantizers and crop from decoded AVC pictures. |
| [`src/repair/avc/ranking.rs`](../src/repair/avc/ranking.rs) | Rank frame numbering and candidate H.264 headers before decoding any pixels. |
| [`src/repair/avc/trials.rs`](../src/repair/avc/trials.rs) | Size H.264 repair workspaces and keep parallel trials in priority order. |
| [`src/repair/avc.rs`](../src/repair/avc.rs) | Find the parameters of H.264 pictures from the pictures alone. |
| [`src/repair/boxes.rs`](../src/repair/boxes.rs) | Boxes of MP4 and MOV files: descriptions of tracks made from their settings alone, and tables for packets at new places. |
| [`src/repair/clips/alignment.rs`](../src/repair/clips/alignment.rs) | Estimate the audio offset from packet order and timestamps. |
| [`src/repair/clips/arrangement.rs`](../src/repair/clips/arrangement.rs) | Build a continuous timeline from recovered picture runs and audio packets. |
| [`src/repair/clips.rs`](../src/repair/clips.rs) | The new movie: every stretch without gaps becomes a clip which begins with a picture that needs no other, and whose sound keeps in step with it. |
| [`src/repair/depth/evidence.rs`](../src/repair/depth/evidence.rs) | Resolve depth using key-frame evidence, surviving headers and trial decodes. |
| [`src/repair/depth/output/tests.rs`](../src/repair/depth/output/tests.rs) | Exercise the staging, cancellation and verification boundaries without relying on a particular system disk capacity or filesystem permissions. |
| [`src/repair/depth/output/writer.rs`](../src/repair/depth/output/writer.rs) | Write the same MP4 media bytes once to each copy. |
| [`src/repair/depth/output.rs`](../src/repair/depth/output.rs) | Stage both interpretations before publishing either file. |
| [`src/repair/depth/preview.rs`](../src/repair/depth/preview.rs) | Decode a matching pair of pictures before creating any repair outputs. |
| [`src/repair/depth/quality.rs`](../src/repair/depth/quality.rs) | Compare interpretations over the same pictures. |
| [`src/repair/depth/report.rs`](../src/repair/depth/report.rs) | Describe evidence separately from whether a second output is viable. |
| [`src/repair/depth/verify.rs`](../src/repair/depth/verify.rs) | Verify the staged repair with the player's readers before publication. |
| [`src/repair/depth.rs`](../src/repair/depth.rs) | Carry HEVC depth decisions with one repair, never across recordings. |
| [`src/repair/guess/timing.rs`](../src/repair/guess/timing.rs) | Estimate recording rates from the longest uninterrupted packet run. |
| [`src/repair/guess.rs`](../src/repair/guess.rs) | Tracks described from settings that were found rather than given: in the media data, in its remains, or by trying. |
| [`src/repair/hdr/static_hdr.rs`](../src/repair/hdr/static_hdr.rs) | Preserve mastering display and content light level SEI and their MP4 forms. |
| [`src/repair/hdr.rs`](../src/repair/hdr.rs) | Keep surviving HEVC colour metadata without deriving HDR from bit depth. |
| [`src/repair/hevc/header.rs`](../src/repair/hevc/header.rs) | Read HEVC bit depth even if only the start of the SPS survives. |
| [`src/repair/hevc/pictures.rs`](../src/repair/hevc/pictures.rs) | Refine HEVC split choices, picture reordering, chroma and display area. |
| [`src/repair/hevc/shapes.rs`](../src/repair/hevc/shapes.rs) | Generate HEVC shape candidates in stable cost and bitstream order. |
| [`src/repair/hevc/x265/tests.rs`](../src/repair/hevc/x265/tests.rs) | Recover synthetic x265 slices with the metadata and index removed. |
| [`src/repair/hevc/x265.rs`](../src/repair/hevc/x265.rs) | Recover x265 settings from surviving notes or verified key pictures. |
| [`src/repair/hevc.rs`](../src/repair/hevc.rs) | Find the parameters of HEVC pictures from the pictures alone, in the same way as for H.264. |
| [`src/repair/matroska.rs`](../src/repair/matroska.rs) | A small Matroska writer. |
| [`src/repair/measure.rs`](../src/repair/measure.rs) | What the samples of a decoded picture tell about parameters that do not change how the data is read. |
| [`src/repair/near.rs`](../src/repair/near.rs) | Healthy files beside the damaged one, the likeliest first. |
| [`src/repair/parts/search.rs`](../src/repair/parts/search.rs) | Recover packet boundaries, sample-aligned gaps and runs of contiguous media. |
| [`src/repair/parts.rs`](../src/repair/parts.rs) | The packets of media data without an index, recognised by their own structure, and the stretches of a file in which all of them are present. |
| [`src/repair/reel.rs`](../src/repair/reel.rs) | The pictures of a sample, decoded with one set of parameters after the other to find out which of them fits. |
| [`src/repair/sample.rs`](../src/repair/sample.rs) | A few pictures of a stretch, on which settings are tried. |
| [`src/repair/scan/detect.rs`](../src/repair/scan/detect.rs) | Recognize candidate containers, media packets and metadata during a recovery scan. |
| [`src/repair/scan/matroska.rs`](../src/repair/scan/matroska.rs) | Recognize Matroska blocks and their boundaries in damaged files. |
| [`src/repair/scan/units.rs`](../src/repair/scan/units.rs) | Distinguish start codes from similarly sized MP4 units. |
| [`src/repair/scan.rs`](../src/repair/scan.rs) | A map of the parts of a file that hold media data, whatever its name or its first bytes say. |
| [`src/repair/settings.rs`](../src/repair/settings.rs) | Choose matching track descriptions before collecting movie packets. |
| [`src/repair/sound/gaps.rs`](../src/repair/sound/gaps.rs) | Locate sound between self-contained JPEG or ProRes pictures. |
| [`src/repair/sound/samples.rs`](../src/repair/sound/samples.rs) | Identify the byte order, bit depth and channel count of raw PCM. |
| [`src/repair/sound.rs`](../src/repair/sound.rs) | Recognise sound between pictures, or in a file of its own. |
| [`src/repair/tests.rs`](../src/repair/tests.rs) | Rebuild media indexes and reject noise without leaving partial files. |
| [`src/repair/wrap/assemble.rs`](../src/repair/wrap/assemble.rs) | Interleave recovered stretches once and feed packets to both files. |
| [`src/repair/wrap/bare.rs`](../src/repair/wrap/bare.rs) | Check the staged bytes of repairs without a container before publishing. |
| [`src/repair/wrap/formats.rs`](../src/repair/wrap/formats.rs) | Read MPEG-4 Part 2 and packet format descriptions. |
| [`src/repair/wrap/headers.rs`](../src/repair/wrap/headers.rs) | Read and validate container headers and identify truncated tracks. |
| [`src/repair/wrap/input.rs`](../src/repair/wrap/input.rs) | Read a recovered range behind its proposed header. |
| [`src/repair/wrap/invent.rs`](../src/repair/wrap/invent.rs) | Infer missing track descriptions and rebuild the corresponding container headers. |
| [`src/repair/wrap/matching.rs`](../src/repair/wrap/matching.rs) | Match streams by packet layout and identify paired audio. |
| [`src/repair/wrap/output.rs`](../src/repair/wrap/output.rs) | Keep the selected track's HEVC decision with both Matroska writers. |
| [`src/repair/wrap/pictures.rs`](../src/repair/wrap/pictures.rs) | Reconstruct video descriptions for packets that lost their container header. |
| [`src/repair/wrap/preview.rs`](../src/repair/wrap/preview.rs) | Read a bounded sample from a recording that lost its track headers. |
| [`src/repair/wrap/segments.rs`](../src/repair/wrap/segments.rs) | Split damaged timelines, verify picture settings and rebase tracks in each clip. |
| [`src/repair/wrap/selection.rs`](../src/repair/wrap/selection.rs) | Prefer a usable original header, then a matching nearby file, then inferred settings. |
| [`src/repair/wrap/streams.rs`](../src/repair/wrap/streams.rs) | Collect packet locations and timestamps when original stream headers are absent. |
| [`src/repair/wrap/target.rs`](../src/repair/wrap/target.rs) | Describe the selected tracks for the recovered Matroska file. |
| [`src/repair/wrap.rs`](../src/repair/wrap.rs) | Collect what is left of files that mark their packets: transport and program streams, Matroska, AVI and Flash files, and bare streams. |
| [`src/repair.rs`](../src/repair.rs) | Give a movie file whose index was never written a new one, and collect what is left of a file that was damaged in other ways. |
| [`src/rtcp.rs`](../src/rtcp.rs) | RFC 3550 sections 6.4 and 6.5. |
| [`src/rtp/playback.rs`](../src/rtp/playback.rs) | Read audio and picture buffers from the active network session. |
| [`src/rtp/session.rs`](../src/rtp/session.rs) | RTSP session negotiation and interleaved transport setup. |
| [`src/rtp/tests.rs`](../src/rtp/tests.rs) | RTP packet reorder, wraparound and timeout regressions. |
| [`src/rtp.rs`](../src/rtp.rs) | RFC 3550, RFC 3551 and RTSP/1.0 interleaved binary streams. |
| [`src/rtp_avc.rs`](../src/rtp_avc.rs) | RFC 6184 non-interleaved packetization. |
| [`src/sbr/complex.rs`](../src/sbr/complex.rs) | Complex samples and arithmetic shared by SBR and parametric stereo. |
| [`src/sbr/header.rs`](../src/sbr/header.rs) | SBR frequency tables, low-band patches and envelope time grids. |
| [`src/sbr/levels.rs`](../src/sbr/levels.rs) | Read SBR energy and noise envelopes with independent delta histories. |
| [`src/sbr/ps/hybrid.rs`](../src/sbr/ps/hybrid.rs) | Hybrid filter bank for the low QMF bands. |
| [`src/sbr/ps.rs`](../src/sbr/ps.rs) | MPEG-4 parametric stereo. |
| [`src/sbr/render.rs`](../src/sbr/render.rs) | Predict, limit and synthesize the upper SBR frequency bands. |
| [`src/sbr/tests.rs`](../src/sbr/tests.rs) | Small, deterministic SBR payloads for coupled gains and frame state. |
| [`src/sbr.rs`](../src/sbr.rs) | Decode spectral band replication and parametric stereo for AAC. |
| [`src/shape.rs`](../src/shape.rs) | The shape of the pixels. |
| [`src/simd/filter.rs`](../src/simd/filter.rs) | Shared filter input, rounding and scalar tail for all CPU paths. |
| [`src/simd/x86.rs`](../src/simd/x86.rs) | AVX2 two-tap sums and scalar tail handling for arbitrary line widths. |
| [`src/simd.rs`](../src/simd.rs) | Runtime selection of wider vector instructions. |
| [`src/stream/tests.rs`](../src/stream/tests.rs) | Check frame counts and absolute offsets for fixed-stride streams. |
| [`src/stream.rs`](../src/stream.rs) | Access fixed-stride streams by absolute sample or frame number. |
| [`src/surround.rs`](../src/surround.rs) | Decoded sound: a stereo mix, and next to it the channels of the file where it has more than two. |
| [`src/system.rs`](../src/system.rs) | What a file from a stranger must not reach: programs and libraries that lie beside it, other computers, devices, and all of the memory. |
| [`src/text.rs`](../src/text.rs) | Parse subtitle cues, styles and local or remote playlist entries. |
| [`src/texture.rs`](../src/texture.rs) | Validate the source pitch and buffer before uploading an SDL texture. |
| [`src/theora/coefficients.rs`](../src/theora/coefficients.rs) | Coefficient run decoding and DC prediction. |
| [`src/theora/motion.rs`](../src/theora/motion.rs) | Macroblock layout, motion modes and vector reconstruction. |
| [`src/theora/rebuild.rs`](../src/theora/rebuild.rs) | Motion compensation, inverse transform and filtering. |
| [`src/theora/setup.rs`](../src/theora/setup.rs) | Stream-specific or fixed quantization, color and Huffman tables. |
| [`src/theora/tests.rs`](../src/theora/tests.rs) | Theora and VP3 block order, token boundaries and quantization tests. |
| [`src/theora/vp3.rs`](../src/theora/vp3.rs) | Fixed VP3 coding tables. |
| [`src/theora.rs`](../src/theora.rs) | Theora 3.2 and VP3.1, after the Theora specification. |
| [`src/timing.rs`](../src/timing.rs) | Display time is independent of decode order. |
| [`src/transition.rs`](../src/transition.rs) | Preload one successor. |
| [`src/ui_type/cache.rs`](../src/ui_type/cache.rs) | Keep repeated control labels on their own SDL renderer between frames. |
| [`src/ui_type.rs`](../src/ui_type.rs) | Embedded desktop faces, glyph fallback, measurement and line fitting. |
| [`src/vc1/field.rs`](../src/vc1/field.rs) | Vector prediction and reconstruction for field pictures. |
| [`src/vc1/field_vectors.rs`](../src/vc1/field_vectors.rs) | VC-1 vector deltas, field scaling and neighbour selection. |
| [`src/vc1/filter.rs`](../src/vc1/filter.rs) | Smoothing and deblocking of reconstructed pictures. |
| [`src/vc1/frame.rs`](../src/vc1/frame.rs) | Frame allocation, reference lighting and output conversion. |
| [`src/vc1/headers.rs`](../src/vc1/headers.rs) | Sequence, picture and entry point header parsing. |
| [`src/vc1/index.rs`](../src/vc1/index.rs) | Seekable elementary stream and RCV access. |
| [`src/vc1/inter.rs`](../src/vc1/inter.rs) | Prediction for progressive P and B frames. |
| [`src/vc1/interlaced.rs`](../src/vc1/interlaced.rs) | Prediction for interlaced VC-1 frames. |
| [`src/vc1/interpolate.rs`](../src/vc1/interpolate.rs) | VC-1 quarter-sample motion interpolation and field-aware edge extension. |
| [`src/vc1/mod.rs`](../src/vc1/mod.rs) | VC-1: Simple, Main and Advanced profiles of SMPTE ST 421, with progressive pictures, interlaced frames and field pairs. |
| [`src/vc1/params.rs`](../src/vc1/params.rs) | Profile-specific picture headers, motion ranges and field parameters. |
| [`src/vc1/picture.rs`](../src/vc1/picture.rs) | Assemble packets and fields in coding order and retain their references. |
| [`src/vc1/planes.rs`](../src/vc1/planes.rs) | Read raw, paired, tiled and differential macroblock flags. |
| [`src/vc1/prediction.rs`](../src/vc1/prediction.rs) | Motion compensation for progressive and interlaced pictures. |
| [`src/vc1/reconstruct.rs`](../src/vc1/reconstruct.rs) | Inverse transforms, macroblock reconstruction and error concealment. |
| [`src/vc1/residual.rs`](../src/vc1/residual.rs) | Coefficient decoding, intra block reconstruction and residual transforms. |
| [`src/vc1/tables.rs`](../src/vc1/tables.rs) | VC-1 codebooks, block shapes and scan order. |
| [`src/vc1/tests.rs`](../src/vc1/tests.rs) | VC-1 prediction, codebook and header regression cases. |
| [`src/vorbis/book.rs`](../src/vorbis/book.rs) | Decode ordered or sparse codewords and expand quantized vector lookups. |
| [`src/vorbis/floor.rs`](../src/vorbis/floor.rs) | Vorbis floor types 0 (line spectral pairs) and 1 (piecewise segments). |
| [`src/vorbis/ogg.rs`](../src/vorbis/ogg.rs) | Shared Ogg page reader for Vorbis and Opus packet streams. |
| [`src/vorbis/residue.rs`](../src/vorbis/residue.rs) | Classify partitions and distribute residue vectors to spectral channels. |
| [`src/vorbis/tests.rs`](../src/vorbis/tests.rs) | Vorbis codebook budgets, residue channel ordering and Ogg recovery. |
| [`src/vorbis/track.rs`](../src/vorbis/track.rs) | Index chained Vorbis streams and reconstruct packet ranges on demand. |
| [`src/vorbis.rs`](../src/vorbis.rs) | Xiph Vorbis I. |
| [`src/vp6/coefficients.rs`](../src/vp6/coefficients.rs) | VP6 arithmetic and Huffman coefficient readers and zero-run contexts. |
| [`src/vp6/dsp.rs`](../src/vp6/dsp.rs) | Transform, interpolation and edge filter. |
| [`src/vp6/mod.rs`](../src/vp6/mod.rs) | On2 VP6 of Flash and AVI files: 8 by 8 transforms with adaptive models, coded by a boolean decoder or by Huffman codes made from the same models. |
| [`src/vp6/models.rs`](../src/vp6/models.rs) | VP6 probability updates and coefficient scan order. |
| [`src/vp6/motion.rs`](../src/vp6/motion.rs) | VP6 motion vector candidates, differences and four-vector prediction. |
| [`src/vp6/packet.rs`](../src/vp6/packet.rs) | VP6 frame headers, coefficient partitions and filter signaling. |
| [`src/vp6/reconstruct.rs`](../src/vp6/reconstruct.rs) | VP6 reference interpolation, deblocking and residual reconstruction. |
| [`src/vp6/tables/types.rs`](../src/vp6/tables/types.rs) | VP6 macroblock type weights by context and preset. |
| [`src/vp6/tables.rs`](../src/vp6/tables.rs) | Numbers prescribed by the format. |
| [`src/vp6/tests.rs`](../src/vp6/tests.rs) | VP6 playback, framing and damaged packet checks. |
| [`src/vp8/filter.rs`](../src/vp8/filter.rs) | Loop filter (RFC 6386 section 15). |
| [`src/vp8/header.rs`](../src/vp8/header.rs) | Read the VP8 frame tag and first partition before scheduling reconstruction. |
| [`src/vp8/mod.rs`](../src/vp8/mod.rs) | VP8 decoder written from RFC 6386. |
| [`src/vp8/motion.rs`](../src/vp8/motion.rs) | Modes of predicted macroblocks and motion compensation (RFC 6386 sections 16 to 18). |
| [`src/vp8/predict.rs`](../src/vp8/predict.rs) | Intra prediction (RFC 6386 section 12). |
| [`src/vp8/residual.rs`](../src/vp8/residual.rs) | Coefficients (RFC 6386 section 13) and transforms (section 14). |
| [`src/vp8/tables.rs`](../src/vp8/tables.rs) | Normative probability and quantizer constants, RFC 6386 §§11,13,14. |
| [`src/vp9/block/candidates.rs`](../src/vp9/block/candidates.rs) | Gather same-reference and alternate motion vectors in VP9 search order. |
| [`src/vp9/block/motion.rs`](../src/vp9/block/motion.rs) | Decode inter modes, interpolation filters and motion vector differences. |
| [`src/vp9/block/references.rs`](../src/vp9/block/references.rs) | Choose references and the probability context for single or compound prediction. |
| [`src/vp9/block.rs`](../src/vp9/block.rs) | Tiles, partitions and block modes (sections 6.4 and 9.3). |
| [`src/vp9/deblock/tests.rs`](../src/vp9/deblock/tests.rs) | Compare scalar and lane filters on flat and changing boundaries. |
| [`src/vp9/deblock.rs`](../src/vp9/deblock.rs) | Loop filter (section 8.8). |
| [`src/vp9/decode.rs`](../src/vp9/decode.rs) | Schedule VP9 tile parsing, probability adaptation, row publication and reconstruction. |
| [`src/vp9/hardware.rs`](../src/vp9/hardware.rs) | Description of frames for decoding by a graphics card. |
| [`src/vp9/header/quantizers.rs`](../src/vp9/header/quantizers.rs) | Quantizer scales for 8-, 10- and 12-bit VP9 frames, section 8.6.1. |
| [`src/vp9/header.rs`](../src/vp9/header.rs) | Uncompressed frame header (section 6.2). |
| [`src/vp9/inter.rs`](../src/vp9/inter.rs) | Motion compensation (section 8.5.2). |
| [`src/vp9/intra.rs`](../src/vp9/intra.rs) | Intra prediction (section 8.5.1). |
| [`src/vp9/jobs.rs`](../src/vp9/jobs.rs) | Schedule software VP9 jobs without waiting for dependency rows. |
| [`src/vp9/mod.rs`](../src/vp9/mod.rs) | VP9 decoder written from the VP9 bitstream specification. |
| [`src/vp9/probs.rs`](../src/vp9/probs.rs) | Probabilities and their adaptation (sections 6.3 and 8.4). |
| [`src/vp9/residual/tokens.rs`](../src/vp9/residual/tokens.rs) | Decode VP9 coefficient tokens and their context probabilities. |
| [`src/vp9/residual.rs`](../src/vp9/residual.rs) | Coefficients and reconstruction (sections 6.4.21 to 6.4.26 and 8.6). |
| [`src/vp9/tables.rs`](../src/vp9/tables.rs) | Normative constants from VP9 bitstream specification v0.7, sections 6, 8 and 10. |
| [`src/vp9/tests.rs`](../src/vp9/tests.rs) | VP9 frame boundary and uncompressed header regressions. |
| [`src/vp9/transform/lanes.rs`](../src/vp9/transform/lanes.rs) | Shared lane operations for inverse cosine and sine transforms. |
| [`src/vp9/transform/sine.rs`](../src/vp9/transform/sine.rs) | Asymmetric sine transforms of four, eight and sixteen lanes. |
| [`src/vp9/transform.rs`](../src/vp9/transform.rs) | Inverse transforms (section 8.7). |
| [`src/vvc/affine.rs`](../src/vvc/affine.rs) | Units with motion that varies inside them, H.266 8.5.5. |
| [`src/vvc/alf/luma.rs`](../src/vvc/alf/luma.rs) | Choose and rotate a luma filter for each 4x4 block. |
| [`src/vvc/alf/region.rs`](../src/vvc/alf/region.rs) | Split tree blocks at virtual boundaries and extend missing neighbours. |
| [`src/vvc/alf.rs`](../src/vvc/alf.rs) | Adaptive loop filter with its use of luma for chroma, H.266 8.8.5. |
| [`src/vvc/aps.rs`](../src/vvc/aps.rs) | Adaptation parameter sets: loop filter coefficients, the luma mapping and scaling lists, H.266 7.3.2.6 and 7.3.2.18 to 7.3.2.20. |
| [`src/vvc/cabac.rs`](../src/vvc/cabac.rs) | Context-adaptive binary arithmetic decoding, H.266 9.3.4.3. |
| [`src/vvc/context.rs`](../src/vvc/context.rs) | Contexts of the arithmetic decoder and their initial values, H.266 9.3.2.2. |
| [`src/vvc/deblock/edge.rs`](../src/vvc/deblock/edge.rs) | Sample filtering along one four-line edge. |
| [`src/vvc/deblock.rs`](../src/vvc/deblock.rs) | Deblocking of block edges, H.266 8.8.3. |
| [`src/vvc/decode.rs`](../src/vvc/decode.rs) | Set up VVC slice decoding and retain the active reference pictures. |
| [`src/vvc/filter.rs`](../src/vvc/filter.rs) | Order of the loop filters and what they share, H.266 8.8. |
| [`src/vvc/hash.rs`](../src/vvc/hash.rs) | Picture checksums sent for testing, H.274 8.6. |
| [`src/vvc/header/slice.rs`](../src/vvc/header/slice.rs) | VVC slice header syntax, entry points and byte alignment. |
| [`src/vvc/header.rs`](../src/vvc/header.rs) | Picture and slice headers, H.266 7.3.2.8, 7.3.7 and 7.3.8. |
| [`src/vvc/inter/merge.rs`](../src/vvc/inter/merge.rs) | Merge candidates and the motion refinements applied to them. |
| [`src/vvc/inter/sent.rs`](../src/vvc/inter/sent.rs) | Explicit VVC motion vectors, predictor selection and precision. |
| [`src/vvc/inter.rs`](../src/vvc/inter.rs) | Motion of inter units and of units that copy from their own picture, H.266 7.3.11.7, 8.5.2, 8.5.4 and 8.6.2. |
| [`src/vvc/intra/border.rs`](../src/vvc/intra/border.rs) | Reconstructed reference lines shared by directional and matrix prediction. |
| [`src/vvc/intra/matrix.rs`](../src/vvc/intra/matrix.rs) | Matrix-based intra prediction and interpolation. |
| [`src/vvc/intra.rs`](../src/vvc/intra.rs) | Prediction from neighbouring samples, H.266 8.4.5.2. |
| [`src/vvc/mod.rs`](../src/vvc/mod.rs) | H.266 / VVC base layer: Main 10 and Main 10 4:4:4 with up to 12 bits. |
| [`src/vvc/motion.rs`](../src/vvc/motion.rs) | Motion vectors and the pictures they point into. |
| [`src/vvc/palette.rs`](../src/vvc/palette.rs) | Palette mode, H.266 7.3.11.6 and 8.4.5.3. |
| [`src/vvc/params/layout.rs`](../src/vvc/params/layout.rs) | Map subpictures and tiles to slices in tree-block traversal order. |
| [`src/vvc/params/parameters.rs`](../src/vvc/params/parameters.rs) | Picture parameter set syntax and tile division. |
| [`src/vvc/params/sequence.rs`](../src/vvc/params/sequence.rs) | Sequence parameter set syntax and tool availability. |
| [`src/vvc/params.rs`](../src/vvc/params.rs) | Sequence and picture parameter sets, H.266 7.3.2.4 and 7.3.2.5. |
| [`src/vvc/picture.rs`](../src/vvc/picture.rs) | Pictures and the side information of the picture being decoded. |
| [`src/vvc/predict/refine.rs`](../src/vvc/predict/refine.rs) | Block refinement, affine and geometric motion compensation. |
| [`src/vvc/predict.rs`](../src/vvc/predict.rs) | Prediction of inter units from reference pictures and of copies from the current picture, H.266 8.5.3, 8.5.6, 8.5.7 and 8.6.3. |
| [`src/vvc/residual/plain.rs`](../src/vvc/residual/plain.rs) | Coefficients coded without a transform. |
| [`src/vvc/residual.rs`](../src/vvc/residual.rs) | Transform coefficient levels, H.266 7.3.11.11 and 9.3.4.2.6 to 9.3.4.2.10. |
| [`src/vvc/samples/resample.rs`](../src/vvc/samples/resample.rs) | Reference resampling and reduced-precision search windows. |
| [`src/vvc/samples/tests.rs`](../src/vvc/samples/tests.rs) | Reference interpolation and edge handling tests. |
| [`src/vvc/samples/window.rs`](../src/vvc/samples/window.rs) | Bounded reference reads with edge extension and panorama wrapping. |
| [`src/vvc/samples.rs`](../src/vvc/samples.rs) | Samples of reference pictures at fractional positions, H.266 8.5.6.3, and the ways to join two predictions, 8.5.6.6 and 8.5.7.2. |
| [`src/vvc/sao.rs`](../src/vvc/sao.rs) | Sample adaptive offset, H.266 8.8.4. |
| [`src/vvc/show.rs`](../src/vvc/show.rs) | Finished pictures: gaps, output and a description, and the packets that containers store. |
| [`src/vvc/tables/filter.rs`](../src/vvc/tables/filter.rs) | Fixed luma filter sets for adaptive loop filtering. |
| [`src/vvc/tables/large.rs`](../src/vvc/tables/large.rs) | Matrix weights for large prediction blocks. |
| [`src/vvc/tables/low16.rs`](../src/vvc/tables/low16.rs) | Secondary transform coefficients for sixteen outputs. |
| [`src/vvc/tables/low48.rs`](../src/vvc/tables/low48.rs) | Secondary transform coefficients for forty-eight outputs. |
| [`src/vvc/tables/small.rs`](../src/vvc/tables/small.rs) | Matrix weights for small and medium prediction blocks. |
| [`src/vvc/tables.rs`](../src/vvc/tables.rs) | Numeric tables of H.266. |
| [`src/vvc/taps.rs`](../src/vvc/taps.rs) | Filters for positions between samples, H.266 tables 27 to 35: for equal sizes, for references about 1.5 times and for those about twice as large. |
| [`src/vvc/tests.rs`](../src/vvc/tests.rs) | Exercise VVC picture decoding and recovery with reference streams. |
| [`src/vvc/texture/prediction.rs`](../src/vvc/texture/prediction.rs) | Intra prediction of luma and chroma with available neighbours. |
| [`src/vvc/texture/quantization.rs`](../src/vvc/texture/quantization.rs) | Sample addition, inverse quantization and matrix selection. |
| [`src/vvc/texture/reconstruction.rs`](../src/vvc/texture/reconstruction.rs) | Inverse quantization, transforms and reconstruction of each piece. |
| [`src/vvc/texture.rs`](../src/vvc/texture.rs) | Transform units, H.266 7.3.11.9 and 7.3.11.10, their residuals, 8.7.2 to 8.7.4, and the reconstruction of units. |
| [`src/vvc/transform.rs`](../src/vvc/transform.rs) | Inverse transforms, H.266 8.7.4. |
| [`src/vvc/tree/children.rs`](../src/vvc/tree/children.rs) | Descend the selected coding tree in decoding order. |
| [`src/vvc/tree/choices.rs`](../src/vvc/tree/choices.rs) | Split eligibility and the H.266 neighbour contexts for signalling it. |
| [`src/vvc/tree.rs`](../src/vvc/tree.rs) | Slice data, coding tree units and the coding tree, H.266 7.3.11. |
| [`src/vvc/unit/modes.rs`](../src/vvc/unit/modes.rs) | Intra prediction direction and inter sub-block selection. |
| [`src/vvc/unit.rs`](../src/vvc/unit.rs) | Coding units, H.266 7.3.11.5, and intra prediction modes, 8.4.2 to 8.4.4. |
| [`src/wake.rs`](../src/wake.rs) | Wake the single SDL event pump without passing job results through SDL. |
| [`src/wide.rs`](../src/wide.rs) | Compile a function once for the baseline target and once with AVX2, and choose between them at run time. |
| [`src/wma/block.rs`](../src/wma/block.rs) | WMA Standard block gains, scale envelopes and spectral reconstruction. |
| [`src/wma/envelope.rs`](../src/wma/envelope.rs) | Reconstruct spectral envelopes from the transmitted LSP coordinates. |
| [`src/wma/packets.rs`](../src/wma/packets.rs) | Choose a packet layout and probe activity without advancing playback. |
| [`src/wma/playback.rs`](../src/wma/playback.rs) | Decode a seek range from the closest WMA Standard history checkpoint. |
| [`src/wma/setup.rs`](../src/wma/setup.rs) | WMA Standard header options and packet index construction. |
| [`src/wma/tests.rs`](../src/wma/tests.rs) | Header, reservoir and exponent checks for WMA Standard. |
| [`src/wma.rs`](../src/wma.rs) | WMA Standard blocks. |
| [`src/wmalossless/blocks.rs`](../src/wmalossless/blocks.rs) | Read each distinct channel interval and reconstruct its coded planes. |
| [`src/wmalossless/prediction.rs`](../src/wmalossless/prediction.rs) | Restore predicted samples and enforce the reconstruction precision. |
| [`src/wmalossless/reset.rs`](../src/wmalossless/reset.rs) | WMA Lossless prediction state at reset boundaries. |
| [`src/wmalossless/state.rs`](../src/wmalossless/state.rs) | Predictor coefficients, channel history and lossless reconstruction state. |
| [`src/wmalossless/tests.rs`](../src/wmalossless/tests.rs) | Regression tests for WMA Lossless prediction, channel layouts and seeking. |
| [`src/wmalossless.rs`](../src/wmalossless.rs) | Lossless frames use the WMA Professional packet index but contribute samples immediately, without a transform window or a priming frame. |
| [`src/wmapro/block.rs`](../src/wmapro/block.rs) | WMA Professional spectrum decoding and gain reconstruction for one block. |
| [`src/wmapro/coupling.rs`](../src/wmapro/coupling.rs) | Group channel coupling and read the corresponding transform matrices. |
| [`src/wmapro/format.rs`](../src/wmapro/format.rs) | Validate WAVE format fields before allocating transform and packet data. |
| [`src/wmapro/frames.rs`](../src/wmapro/frames.rs) | Parse window sequences, trims and transform frames. |
| [`src/wmapro/index.rs`](../src/wmapro/index.rs) | WMA Professional and Lossless frame indexing across packet boundaries. |
| [`src/wmapro/playback.rs`](../src/wmapro/playback.rs) | Collect split WMA Professional frames and decode a seek range. |
| [`src/wmapro/tests.rs`](../src/wmapro/tests.rs) | WMA Professional and Lossless packet, transform and boundary regressions. |
| [`src/wmapro.rs`](../src/wmapro.rs) | WMA Professional, multichannel transforms with vector and run/level coding. |
| [`src/wmavoice/excitation.rs`](../src/wmavoice/excitation.rs) | Reconstruct one WMA Voice excitation frame before filtering either half. |
| [`src/wmavoice/packet.rs`](../src/wmavoice/packet.rs) | WMA Voice superframe parsing and bounded continuation assembly. |
| [`src/wmavoice/playback.rs`](../src/wmavoice/playback.rs) | Load speech packets, retain checkpoints and seek between groups. |
| [`src/wmavoice/pulse.rs`](../src/wmavoice/pulse.rs) | Decode adaptive pulse positions in two consecutive 80-sample windows. |
| [`src/wmavoice/tests.rs`](../src/wmavoice/tests.rs) | Packet splits, pitch windows and seek regressions for WMA Voice. |
| [`src/wmavoice.rs`](../src/wmavoice.rs) | Experimental WMA Voice ten- and sixteen-pole noise, fixed and adaptive speech frames. |
| [`src/wmavoice_post.rs`](../src/wmavoice_post.rs) | WMA Voice enhancement operates on 80-sample halves after LPC synthesis. |
| [`src/wmv.rs`](../src/wmv.rs) | Shared WMV scan orders and the VC-1 decoder. |
| [`tests/av1_matrix.py`](../tests/av1_matrix.py) | Compare AV1 encoders using synthetic FFmpeg fixtures and references. |
| [`tests/avc.rs`](../tests/avc.rs) | Exact pictures of small H.264 streams. |
| [`tests/awake.py`](../tests/awake.py) | Identify the bus client keeping the computer awake during mpris.sh. |
| [`tests/channels.py`](../tests/channels.py) | Compare every channel of surround sound with what FFmpeg decodes. |
| [`tests/codec_cases/__init__.py`](../tests/codec_cases/__init__.py) | Synthetic codec fixtures organized by stream family. |
| [`tests/codec_cases/advanced.py`](../tests/codec_cases/advanced.py) | VC-1 Advanced progressive and interlaced picture comparisons. |
| [`tests/codec_cases/advanced_motion.py`](../tests/codec_cases/advanced_motion.py) | Advanced profile motion directions, vector counts and refresh. |
| [`tests/codec_cases/asf.py`](../tests/codec_cases/asf.py) | Packed ASF audio, WMA Standard windows and low bit rates. |
| [`tests/codec_cases/audio.py`](../tests/codec_cases/audio.py) | Windows Media timing, DVD, Vorbis and Opus comparisons. |
| [`tests/codec_cases/av1.py`](../tests/codec_cases/av1.py) | AV1 intra modes, motion, reference reuse and restoration. |
| [`tests/codec_cases/avc.py`](../tests/codec_cases/avc.py) | AVC order, field pairs, AAC extension bands and playback lifetimes. |
| [`tests/codec_cases/avc_vectors.py`](../tests/codec_cases/avc_vectors.py) | Synthetic AVC stream construction and MP4 offset relocation. |
| [`tests/codec_cases/containers.py`](../tests/codec_cases/containers.py) | MPEG streams, image formats, large media and track selection. |
| [`tests/codec_cases/dolby.py`](../tests/codec_cases/dolby.py) | E-AC-3 speaker mapping, coupling and hybrid transform tests. |
| [`tests/codec_cases/field_maps.py`](../tests/codec_cases/field_maps.py) | VC-1 field headers, reference maps and four-vector anchors. |
| [`tests/codec_cases/fields.py`](../tests/codec_cases/fields.py) | VC-1 field order, motion and residual regression vectors. |
| [`tests/codec_cases/lossless.py`](../tests/codec_cases/lossless.py) | WMA Lossless literal frames, window sizes and adaptive PCM. |
| [`tests/codec_cases/lossless_boundaries.py`](../tests/codec_cases/lossless_boundaries.py) | WMA Lossless unit lengths, frame boundaries and channel groups. |
| [`tests/codec_cases/lossless_impulses.py`](../tests/codec_cases/lossless_impulses.py) | WMA Lossless seeded impulses and signed deltas at the PCM extremes. |
| [`tests/codec_cases/lossless_predictors.py`](../tests/codec_cases/lossless_predictors.py) | WMA Lossless predictors, channel differences and cascades. |
| [`tests/codec_cases/professional.py`](../tests/codec_cases/professional.py) | WMA Professional frame boundaries, scale factors and gain. |
| [`tests/codec_cases/professional_channels.py`](../tests/codec_cases/professional_channels.py) | WMA Professional channel groups, layouts, masks and rotations. |
| [`tests/codec_cases/professional_levels.py`](../tests/codec_cases/professional_levels.py) | WMA Professional trimming, levels, escaped runs and changes. |
| [`tests/codec_cases/reference.py`](../tests/codec_cases/reference.py) | FFmpeg comparisons and player examples scoped to one test directory. |
| [`tests/codec_cases/reservoir.py`](../tests/codec_cases/reservoir.py) | WMA frame reservoirs, markers and high-band substitution. |
| [`tests/codec_cases/standard.py`](../tests/codec_cases/standard.py) | WMA Standard noise, seeking and window changes. |
| [`tests/codec_cases/standard_bands.py`](../tests/codec_cases/standard_bands.py) | WMA Standard coding bands, transitions, dither and payloads. |
| [`tests/codec_cases/standard_payload.py`](../tests/codec_cases/standard_payload.py) | Compare encoder coefficients under fixed and variable WMA1 windows. |
| [`tests/codec_cases/survey_audio.py`](../tests/codec_cases/survey_audio.py) | Audio codecs and multichannel layouts in the compatibility survey. |
| [`tests/codec_cases/survey_images.py`](../tests/codec_cases/survey_images.py) | Raw pictures, stills and animation in the compatibility survey. |
| [`tests/codec_cases/survey_legacy.py`](../tests/codec_cases/survey_legacy.py) | Legacy video and editing formats in the compatibility survey. |
| [`tests/codec_cases/survey_options.py`](../tests/codec_cases/survey_options.py) | Default stream properties and encoder arguments for the survey. |
| [`tests/codec_cases/survey_video.py`](../tests/codec_cases/survey_video.py) | AVC, HEVC, VP8, VP9 and AV1 in the compatibility survey. |
| [`tests/codec_cases/vc1.py`](../tests/codec_cases/vc1.py) | VC-1 Simple and Main profile prediction and transforms. |
| [`tests/codec_cases/vc1_motion.py`](../tests/codec_cases/vc1_motion.py) | Pack VC-1 pictures and exercise mixed and refreshed motion. |
| [`tests/codec_cases/vc1_transforms.py`](../tests/codec_cases/vc1_transforms.py) | VC-1 transform sizes, quadrant masks, and per-block coefficient runs. |
| [`tests/codec_cases/vc1_units.py`](../tests/codec_cases/vc1_units.py) | Generate VC-1 bitstreams and compare their decoded frames. |
| [`tests/codec_cases/video.py`](../tests/codec_cases/video.py) | VP8, VP9 and HEVC frame and seek comparisons. |
| [`tests/codec_cases/voice.py`](../tests/codec_cases/voice.py) | WMA Voice adaptive excitation, offsets and postfilters. |
| [`tests/codec_cases/voice_modes.py`](../tests/codec_cases/voice_modes.py) | WMA Voice interpolation, enhancement, switching and comfort noise. |
| [`tests/codec_cases/wma_wave.py`](../tests/codec_cases/wma_wave.py) | Generate WMA packet streams and compare PCM samples across profiles. |
| [`tests/codec_parity.py`](../tests/codec_parity.py) | Check byte-for-byte parity with a previous build across codec changes. |
| [`tests/codecs.py`](../tests/codecs.py) | Compare synthetic streams with independent decoders in a temp folder. |
| [`tests/compat.py`](../tests/compat.py) | Compatibility survey for every claimed codec. |
| [`tests/conform.py`](../tests/conform.py) | Compare decoded pictures bit for bit with FFmpeg. |
| [`tests/desktop_bus.py`](../tests/desktop_bus.py) | Check whether this host can start the private desktop test bus. |
| [`tests/desktop_check.py`](../tests/desktop_check.py) | Generate local A/V cues and record a human desktop playback check. |
| [`tests/distros.py`](../tests/distros.py) | Install the Linux package on old and new systems and play a film there. |
| [`tests/dvd_fixture.py`](../tests/dvd_fixture.py) | Minimal unencrypted VMG and VTS tables with a split VOB and two chapters. |
| [`tests/field_cabac.py`](../tests/field_cabac.py) | Small CABAC encoder for deterministic AVC field residual tests only. |
| [`tests/fixtures/mod.rs`](../tests/fixtures/mod.rs) | Load and decode the shared binary test vectors stored as Base64. |
| [`tests/gpu_benchmark.py`](../tests/gpu_benchmark.py) | Compare software and hardware decode with native pixel readback. |
| [`tests/graphics.py`](../tests/graphics.py) | Test the graphics card of this computer and save what was found. |
| [`tests/graphics_report.py`](../tests/graphics_report.py) | Format graphics-card diagnostics without running any device checks. |
| [`tests/hostile.py`](../tests/hostile.py) | Play damaged files and see that nothing worse than an error happens. |
| [`tests/hybrid.py`](../tests/hybrid.py) | Build E-AC-3 frames with one six-block exponent region, ETSI E.2.4. |
| [`tests/large_video.rs`](../tests/large_video.rs) | Verify random access in large containers using two VP8 keyframes. |
| [`tests/local.py`](../tests/local.py) | Run the Bear Player checks locally. |
| [`tests/lossless.py`](../tests/lossless.py) | Compare lossless video formats sample by sample with FFmpeg. |
| [`tests/matrix.py`](../tests/matrix.py) | Optional integration tests. |
| [`tests/mpris.sh`](../tests/mpris.sh) | Exercise media keys and the Linux tray in a private D-Bus session. |
| [`tests/network.py`](../tests/network.py) | Loopback HTTPS, HLS and cleanup checks. |
| [`tests/network.rs`](../tests/network.rs) | Check remote playback, playlists and streaming with local servers. |
| [`tests/network_player.py`](../tests/network_player.py) | Build the network test executable before starting loopback deadlines. |
| [`tests/partial.py`](../tests/partial.py) | Play files with missing parts and compare them with the whole ones. |
| [`tests/partial.rs`](../tests/partial.rs) | Files of which parts have not arrived yet: zeros in place of the data, or an end that is too early. |
| [`tests/pcm_reference.py`](../tests/pcm_reference.py) | Compare seeded PCM vectors with exact, independently scaled sample pairs. |
| [`tests/photos/generate.py`](../tests/photos/generate.py) | Rebuild the synthetic photo fixtures with Pillow, pillow-heif and FFmpeg. |
| [`tests/photos/limits.rs`](../tests/photos/limits.rs) | Repeatable large-image measurements without keeping large fixture files. |
| [`tests/photos/mod.rs`](../tests/photos/mod.rs) | Read synthetic images shared by the decoder and isolated worker tests. |
| [`tests/photos.rs`](../tests/photos.rs) | Exercise photo dispatch and sample values with independent encoders. |
| [`tests/playback.rs`](../tests/playback.rs) | Exercise media decoding, captions and playback state transitions. |
| [`tests/quick.py`](../tests/quick.py) | Films that start before all of the file is known must show the same pictures and play the same sound as after a complete reading, from any place and whenever the rest becomes known. |
| [`tests/repair.py`](../tests/repair.py) | Repair damaged movies and compare them with the originals. |
| [`tests/repair_cases/__init__.py`](../tests/repair_cases/__init__.py) | Generate repair fixtures and measure recovery against known samples. |
| [`tests/repair_cases/catalog.py`](../tests/repair_cases/catalog.py) | Recording presets used by the repair regression groups. |
| [`tests/repair_cases/islands.py`](../tests/repair_cases/islands.py) | Recover disconnected regions and compare packet order and timing. |
| [`tests/repair_cases/media.py`](../tests/repair_cases/media.py) | Create synthetic recordings, remove movie indexes and inspect streams. |
| [`tests/repair_depth.py`](../tests/repair_depth.py) | Check HEVC bit depth and packet preservation after index loss. |
| [`tests/repair_options.py`](../tests/repair_options.py) | Evidence selection, colour preservation, previews and batch results. |
| [`tests/repair_packets.py`](../tests/repair_packets.py) | Recover short HEVC slices interleaved with AAC after MP4 index loss. |
| [`tests/restless.py`](../tests/restless.py) | Open menus at random, move over others, choose, and switch to other programs and back, and see whether the window always answers and the film goes on. |
| [`tests/robustness.rs`](../tests/robustness.rs) | Small deterministic corpus for decoder regression tests. |
| [`tests/rtp_video.py`](../tests/rtp_video.py) | Serve H.264 on loopback over RTP/UDP or RTSP interleaved TCP. |
| [`tests/sign-update.ps1`](../tests/sign-update.ps1) | Exercise both signing gates with disposable certificates and no PFX. |
| [`tests/soak.py`](../tests/soak.py) | Generate a dense 4 GiB AVC I_PCM + AAC movie with NumPy and FFmpeg. |
| [`tests/stream.rs`](../tests/stream.rs) | Check sample and frame accuracy across stream seeks. |
| [`tests/stumble.py`](../tests/stumble.py) | Play difficult Matroska files on a player that stumbles, and see whether it ever stands still. |
| [`tests/surround.rs`](../tests/surround.rs) | Films with more than two channels keep them all, next to the stereo mix. |
| [`tests/sync.py`](../tests/sync.py) | Compare flash and pulse timing in the indexed player and test oracle. |
| [`tests/test_codec_parity.py`](../tests/test_codec_parity.py) | Prove the old and new decoder comparison catches output and error changes. |
| [`tests/test_codec_vectors.py`](../tests/test_codec_vectors.py) | Verify bit-level boundaries used by the independent codec fixtures. |
| [`tests/test_coverage.py`](../tests/test_coverage.py) | Guard line counting, Git diff selection and missing coverage inputs. |
| [`tests/test_coverage_errors.py`](../tests/test_coverage_errors.py) | Reject failed profile writes even after successful media comparisons. |
| [`tests/test_coverage_partial.py`](../tests/test_coverage_partial.py) | Keep partial coverage tied to quick's real fixtures and parity verdict. |
| [`tests/test_coverage_rtp.py`](../tests/test_coverage_rtp.py) | Verify the instrumented RTP workload without media or a live socket. |
| [`tests/test_coverage_scenarios.py`](../tests/test_coverage_scenarios.py) | Keep non-interactive player coverage tied to real, successful workloads. |
| [`tests/test_desktop_bus.py`](../tests/test_desktop_bus.py) | Confirm that only unavailable desktop prerequisites skip the live test. |
| [`tests/test_diagnostics.py`](../tests/test_diagnostics.py) | Exercise CLI reports with no graphics device or physical display. |
| [`tests/test_gpu_benchmark.py`](../tests/test_gpu_benchmark.py) | Ensure only validated hardware runs contribute GPU performance data. |
| [`tests/test_guide.py`](../tests/test_guide.py) | Check local targets and anchors after moving documentation or menus. |
| [`tests/test_installed.py`](../tests/test_installed.py) | Verify the files and desktop tools available to an installed README. |
| [`tests/test_media_harness.py`](../tests/test_media_harness.py) | Keep media comparisons and prebuilt survey routing strict. |
| [`tests/test_network_player.py`](../tests/test_network_player.py) | Verify that Cargo cannot consume the network tests' playback timeout. |
| [`tests/test_publish_release.py`](../tests/test_publish_release.py) | Check draft publication, upgrade evidence and release links offline. |
| [`tests/test_quality.py`](../tests/test_quality.py) | Regression tests for source coverage, lint failures and PCM checks. |
| [`tests/test_regression_gate.py`](../tests/test_regression_gate.py) | A missing mandatory step or sample cannot silently pass. |
| [`tests/test_release.py`](../tests/test_release.py) | Exercise release metadata and verification using local package fixtures. |
| [`tests/test_repair_encoders.py`](../tests/test_repair_encoders.py) | Keep optional encoding separate from independent decoding. |
| [`tests/test_restless.py`](../tests/test_restless.py) | The menu and focus stress driver requires a real completion signal. |
| [`tests/test_rtp_video.py`](../tests/test_rtp_video.py) | Check late UDP joins without depending on socket or build timing. |
| [`tests/test_rust_graph.py`](../tests/test_rust_graph.py) | Exercise module discovery, dependency direction and cycle evidence. |
| [`tests/test_timings.py`](../tests/test_timings.py) | Check the performance diagnostics for the damaged-file suite. |
| [`tests/test_update_release.py`](../tests/test_update_release.py) | Check final checksum filenames and the installer version source. |
| [`tests/test_wma_harness.py`](../tests/test_wma_harness.py) | Exercise the Windows Media fixture runner without a Windows SDK. |
| [`tests/threads.py`](../tests/threads.py) | Play files with different numbers of decoding threads and compare what comes out: pixels, inspector data, field order and lost packets. |
| [`tests/tray_host.py`](../tests/tray_host.py) | Act as two consecutive Linux tray hosts on the private bus in mpris.sh. |
| [`tests/upgrade.ps1`](../tests/upgrade.ps1) | Verify the signed installer against a real per-user v0.6.7 installation. |
| [`tests/upgrade.sh`](../tests/upgrade.sh) | Install, upgrade, play through D-Bus and purge both native Debian packages. |
| [`tests/video.rs`](../tests/video.rs) | Small video streams whose samples have to match FFmpeg exactly. |
| [`tests/voice_adaptive_calibration.py`](../tests/voice_adaptive_calibration.py) | Fit WMA Voice adaptive gain and phase tables from synthetic pulses. |
| [`tests/voice_calibration.py`](../tests/voice_calibration.py) | Optional calibration for the WMA Voice noise and fixed speech models. |
| [`tests/voice_corpus.py`](../tests/voice_corpus.py) | Check the seven Windows Voice test files from WaxFlow at 689f5a7. |
| [`tests/voice_residual_calibration.py`](../tests/voice_residual_calibration.py) | Optional WMA Voice joint spectral calibration, using synthetic WAVs. |
| [`tests/windows_wma.cpp`](../tests/windows_wma.cpp) | Test-only Windows Media Format SDK bridge. |
| [`tests/windows_wma.py`](../tests/windows_wma.py) | Generate or capture Windows Media fixtures on Windows. |
| [`tests/wma1_windows.py`](../tests/wma1_windows.py) | Diagnose WMA1 window boundaries after building the release pcm example. |
| [`tests/wma_cases/__init__.py`](../tests/wma_cases/__init__.py) | Windows Media fixture generation, replay and comparator self-tests. |
| [`tests/wma_cases/checks.py`](../tests/wma_cases/checks.py) | Self-test the Windows Media comparator without requiring the Windows SDK. |
| [`tests/wma_cases/compare.py`](../tests/wma_cases/compare.py) | Compare decoded Windows Media audio against reference PCM and profiles. |
| [`tests/wma_cases/fixtures.py`](../tests/wma_cases/fixtures.py) | Inventory SDK formats and generate, capture or verify each fixture. |
| [`tests/wma_corpus.py`](../tests/wma_corpus.py) | Replay original Windows encoder test signals from a local WaxFlow checkout. |
| [`tools/code_map.py`](../tools/code_map.py) | Build the source index from opening descriptions and check its freshness. |
| [`tools/coverage.py`](../tools/coverage.py) | Measure Rust line coverage from unit tests and real playback scenarios. |
| [`tools/coverage_partial.py`](../tools/coverage_partial.py) | Compare partial and complete playback with the existing quick fixtures. |
| [`tools/coverage_rtp.py`](../tools/coverage_rtp.py) | Measure the existing loopback RTP and RTSP video checks without a build. |
| [`tools/coverage_scenarios.py`](../tools/coverage_scenarios.py) | Run isolated coverage workloads with prebuilt programs. |
| [`tools/lint.py`](../tools/lint.py) | Reject compiler warnings and Clippy diagnostics across Cargo targets. |
| [`tools/publish.py`](../tools/publish.py) | Publish a complete Bear Player draft after checking native test receipts. |
| [`tools/quality.py`](../tools/quality.py) | Check the code map and enforce the reviewed Bear Design limits. |
| [`tools/release.py`](../tools/release.py) | Assemble changes and verify release artifacts and test records. |
| [`tools/rust_graph.py`](../tools/rust_graph.py) | Inventory Rust module references and show cycles with source evidence. |
| [`tools/upgrade.py`](../tools/upgrade.py) | Run a native upgrade on a clean hosted runner and bind the test receipt. |
