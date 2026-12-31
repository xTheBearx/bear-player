"""Compare synthetic streams with independent decoders in a temp folder."""

import subprocess as sp
import tempfile
from pathlib import Path

from codec_cases import (
    advanced,
    asf,
    audio,
    dolby,
    av1,
    avc,
    containers,
    fields,
    field_maps,
    lossless,
    lossless_boundaries,
    lossless_predictors,
    professional,
    professional_channels,
    professional_levels,
    reservoir,
    standard,
    standard_bands,
    vc1,
    video,
    voice,
    voice_modes,
)
from codec_cases.reference import Reference
from windows_wma import self_test as check_wma_comparator


def check_av1(rig):
    av1.lossless(rig)
    av1.edges(rig)
    av1.grain(rig)
    av1.filtered(rig)
    av1.gradients(rig)
    av1.quantization(rig)
    av1.pairs(rig)
    av1.restoration(rig)
    av1.sparse(rig)
    av1.motion(rig)
    av1.warped_motion(rig)
    av1.reuse(rig)


def check_video(rig):
    video.web(rig)
    video.depth(rig)
    video.precision(rig)
    video.slices(rig)


def check_asf(rig):
    asf.audio(rig)
    asf.spectral(rig)


def check_voice(rig):
    voice.adaptive(rig)
    voice.offsets(rig)
    voice_modes.interpolation(rig)
    voice_modes.enhancement(rig)
    voice_modes.switches(rig)
    voice_modes.comfort(rig)


def check_standard(rig):
    standard.noise(rig)
    standard.seeking(rig)
    standard.windows(rig)
    standard.flags(rig)
    standard.pairs(rig)
    standard_bands.band(rig)
    standard_bands.transitions(rig)
    standard_bands.dither(rig)
    standard_bands.cutoff(rig)
    standard_bands.fixed(rig)
    standard_bands.payload(rig)


def check_professional(rig):
    professional.vectors(rig)
    professional.overlap(rig)
    professional.continuations(rig)
    professional.padding(rig)
    professional.gain(rig)
    professional_channels.groups(rig)
    professional_channels.layouts(rig)
    professional_channels.envelope(rig)
    professional_channels.masks(rig)
    professional_channels.rotations(rig)
    professional_levels.trims(rig)
    professional_levels.levels(rig)
    tables = professional_levels.runs(rig)
    professional_levels.changes(rig, tables)


def check_lossless(rig):
    lossless.literal(rig)
    lossless.windows(rig)
    lossless.adaptive(rig)
    lossless_boundaries.lengths(rig)
    lossless_boundaries.boundaries(rig)
    lossless_predictors.predictor(rig)
    lossless_predictors.stereo(rig)
    lossless_predictors.impulses(rig)
    lossless_predictors.difference(rig)
    lossless_predictors.cascade(rig)


def check_reservoir(rig):
    reservoir.frames(rig)
    reservoir.substitution(rig)
    reservoir.escapes(rig)
    reservoir.sizes(rig)


def check_fields(rig):
    fields.parity(rig)
    fields.residual(rig)
    fields.intra(rig)
    field_maps.maps(rig)
    field_maps.anchors(rig)
    fields.intensity(rig)
    fields.mixed(rig)


def check_audio(rig):
    audio.delays(rig)
    dolby.channels(rig)
    dolby.coupling(rig)
    dolby.hybrid_audio(rig)
    audio.disc(rig)
    audio.dither(rig)
    audio.opus(rig)


def check_containers(rig):
    containers.program(rig)
    containers.covers(rig)
    containers.tracks(rig)


def check_avc(rig):
    high, videos = avc.ordering(rig)
    avc.fields(rig, high, videos)
    avc.aac(rig)
    avc.lifetime(rig)


def main():
    # A normal Cargo build can replace the examples while we check WMA modes.
    target = Path("target/codec-checks").resolve()
    examples = target / "release" / "examples"
    sp.run(
        [
            "cargo", "build", "--release", "--locked", "--features",
            "wma-trace", "--examples", "--target-dir", target,
        ],
        check=True,
    )
    check_wma_comparator(examples, ["lossless-literal"])
    with tempfile.TemporaryDirectory() as temp:
        rig = Reference(Path(temp), examples)
        check_av1(rig)
        check_video(rig)
        check_asf(rig)
        check_voice(rig)
        check_standard(rig)
        check_professional(rig)
        check_lossless(rig)
        check_reservoir(rig)
        advanced.run(rig, vc1.run(rig))
        check_fields(rig)
        check_audio(rig)
        check_containers(rig)
        check_avc(rig)


if __name__ == "__main__":
    main()
