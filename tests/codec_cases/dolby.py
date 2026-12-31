"""E-AC-3 speaker mapping, coupling and hybrid transform tests."""

import array
import base64
import math
from pathlib import Path

from hybrid import checksum

from .reference import STEREO


def _block_offsets(rig, core):
    # E.1.3.2.27. Repackage the stereo core with block offsets just
    # below, at and above the 512-word boundary.
    original=f"{int.from_bytes(core,'big'):0{len(core)*8}b}"
    assert original[107]=="0"
    for words in (511,512,513):
        width=4+(words-1).bit_length()
        offsets="".join(
            f"{pos+5*width:0{width}b}"
            for pos in (2378,3781,4356,4931,5506)
        )
        bits=(
            original[:21]+f"{words-1:011b}"+original[32:107]
            +"1"+offsets+original[108:-16]
        )
        data=checksum(
            bytearray(int(bits.ljust(words*16,"0"),2).to_bytes(words*2,"big"))
        )
        name=f"block-start-{words}.eac3"
        (rig.root/name).write_bytes(data*8)
        pcm=array.array("f",rig.example("pcm",name))
        ref=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        assert len(pcm)==len(ref)==8*1536*2
        assert max(abs(x-y) for x,y in zip(pcm,ref))<0.002
        rig.example("seek",name)
    print("E-AC-3 variable-width block offsets and seeking OK")
    return original


def _restore_transient(plain, actual, onset, extension):
    expected=plain[:]
    pn=256+onset%256
    for base in range(0,len(plain)//2,4*1536):
        start=base+onset-pn-extension-256
        source=base+onset-512-2*pn
        for j in range(base+onset-start):
            fade=min(j/255,(base+onset-start-j-1)/127,1)
            weight=math.sin(math.pi*fade/2)**2
            expected[2*(start+j)]=(
                plain[2*(start+j)]*(1-weight)
                +plain[2*(source+j)]*weight
            )
    assert max(abs(x-y) for x,y in zip(plain,expected))>0.01
    assert max(abs(x-y) for x,y in zip(actual,expected))<0.002


def _transient(rig, core, original):
    # E.2.7. Signal a left-channel onset in a later frame. Compare to
    # a separate time-domain reconstruction using the original stereo PCM.
    onset,extension=3972,72
    bits=(
        original[:58]+"1"+original[59:107]+"1"
        +f"{onset//4:010b}{extension:08b}"+"0"+original[107:]
    )
    marked=checksum(
        bytearray(int(bits[:len(original)],2).to_bytes(len(core),"big"))
    )
    name="transient.eac3"
    (rig.root/name).write_bytes((marked+core*3)*5)
    (rig.root/"plain.eac3").write_bytes(core*20)
    plain=array.array("f",rig.example("pcm","plain.eac3"))
    actual=array.array("f",rig.example("pcm",name))
    assert len(actual)==len(plain)==20*1536*2
    _restore_transient(plain, actual, onset, extension)
    rig.ff("-i",name,"-c","copy",name+".mkv")
    assert rig.example("pcm",name+".mkv")==actual.tobytes()
    rig.example("seek",name,name+".mkv")
    print("E-AC-3 transient pre-noise correction across frames and seeks OK")


def _dependent_mix(rig, core, mapped):
    for mask in (512,40960):
        name=f"dependent-{mask}.eac3"
        (rig.root/name).write_bytes((core+mapped(mask))*8)
        pcm=array.array("f",rig.example("pcm",name))
        # Surround channels are mixed 3 dB lower, without overflow.
        expected=array.array("f",rig.ff("-i",name,*STEREO,"-f","f32le","-"))
        assert len(pcm)==len(expected)==8*1536*2
        assert math.sqrt(
            sum((x-y)**2 for x,y in zip(expected,pcm))/len(pcm)
        )<0.0001
        rig.ff("-i",name,"-c","copy",name+".mkv")
        assert rig.example("pcm",name+".mkv")==pcm.tobytes()
        rig.example("seek",name,name+".mkv")


def channels(rig):
    # Two 48 kHz tones (440 Hz core, 960 Hz extension) sharing one 32 ms
    # interval. The custom map starts after chanmape at bit 52 of stream 1.
    raw=base64.decodebytes(
        (Path(__file__).parents[1]/"fixtures"/"dependent.eac3.b64").read_bytes()
    )
    core,dep=raw[:768],raw[768:]
    def mapped(mask,stream=0):
        bits=int.from_bytes(dep,"big")
        shift=len(dep)*8-68
        bits=(bits&~(65535<<shift))|(mask<<shift)
        data=bytearray(bits.to_bytes(len(dep),"big"))
        data[2]|=stream<<3
        return checksum(data)
    assert mapped(512)==dep
    original = _block_offsets(rig, core)
    _transient(rig, core, original)
    _dependent_mix(rig, core, mapped)
    (rig.root/"anchors.eac3").write_bytes(raw*258)
    rig.example("seek","anchors.eac3")
    for invalid in [dep,core+dep[:-1],core+mapped(32768)]:
        (rig.root/"bad.eac3").write_bytes(invalid)
        assert b"Unsupported or invalid" in rig.example("check","bad.eac3")
    print(
        "E-AC-3 dependent speaker mapping, packet grouping, "
        "malformed input and seeking OK"
    )


def _check_spectral_energy(a, ref):
    # The independently seeded noise differs. Compare energy in
    # the full signal and after two first differences.
    for order in range(3):
        ratio = sum(x * x for x in a) / sum(x * x for x in ref)
        assert 0.8 < ratio < 1.2, (order, ratio)
        a = [x - y for x, y in zip(a, a[1:])]
        ref = [x - y for x, y in zip(ref, ref[1:])]


def _spectral_noise(rig, name, spectral, noisy):
    data = bytearray(spectral)
    if noisy:
        # Change the five-bit blend field from 31 to zero.
        assert data[13] >> 3 == 31
        data[13] &= 7
        data = checksum(data)
    (rig.root / name).write_bytes(data * 8)


def _spectral(rig):
    # Single mono E-AC-3 interval built from a 6600 Hz tone. SPX copies
    # bins starting at 61 into 133..229 and crosses one source wrap.
    spectral = base64.decodebytes(
        (
            Path(__file__).parents[1] / "fixtures" / "spectral.eac3.b64"
        ).read_bytes()
    )
    for noisy in (False, True):
        name = f"spectral-{noisy}.eac3"
        _spectral_noise(rig, name, spectral, noisy)
        output = rig.example("pcm", name)
        assert output == rig.example("pcm", name)
        a = array.array("f", output)[::2]
        ref = array.array("f", rig.ff("-i", name, "-f", "f32le", "-"))
        assert len(a) == len(ref) == 12288
        if noisy:
            _check_spectral_energy(a, ref)
        else:
            assert (
                math.sqrt(sum((x - y) ** 2 for x, y in zip(a, ref)) / len(a))
                < 0.0001
            )
        rig.example("seek", name)
    print("E-AC-3 spectral extension, attenuation, noise energy and seeking OK")


def _coupled_frame(bits, gain):
    # Table E.2.8, sub-bands 12 through 18. Custom band edges
    # at bins 133, 145, 181 and 217 match the conventional frame.
    header = "1" + "1010" + "1100" + "1" + "011011" + "0"
    params = "00100" * 3 + f"{gain:05b}" * 3 + "0" * 19
    encoded = bits[:110] + header + params + bits[173:-18]
    encoded = encoded[:21] + f"{385:011b}" + encoded[32:]
    packet = checksum(
        bytearray(int(encoded.ljust(772 * 8, "0"), 2).to_bytes(772, "big"))
    )
    return packet


def _coupled_samples(samples, reference, gain, ratio):
    assert len(samples) == len(reference) == 24576
    for channel in (0, 1):
        actual = samples[channel::2]
        expected = reference[channel::2]
        if channel == 0 or gain == 4:
            assert (
                math.sqrt(
                    sum((a - b) ** 2 for a, b in zip(actual, expected))
                    / len(actual)
                )
                < 0.0001
            )
        measured = math.sqrt(
            sum(a * a for a in actual) / sum(a * a for a in expected)
        )
        assert abs(measured - (ratio if channel else 1)) < 0.02


def coupling(rig):
    _spectral(rig)
    # Recode the coupling parameters of one 15.1 kHz stereo frame
    # without changing the exponents, allocation or quantized audio.
    core = base64.decodebytes(
        (
            Path(__file__).parents[1] / "fixtures" / "coupling.eac3.b64"
        ).read_bytes()
    )
    (rig.root / "conventional.eac3").write_bytes(core * 8)
    reference = array.array(
        "f", rig.ff("-i", "conventional.eac3", "-f", "f32le", "-")
    )
    bits = "".join(f"{x:08b}" for x in core)
    # Coordinate reuse and reserved fields in blocks 1 through 5.
    for offset in (5567, 5031, 4495, 3959, 2595):
        assert bits[offset : offset + 2] == "00"
        bits = bits[:offset] + "00000" + bits[offset + 2 :]
    for gain, ratio in [(4, 1), (8, 0.5), (31, 0)]:
        packet = _coupled_frame(bits, gain)
        name = f"ecpl-{gain}.eac3"
        (rig.root / name).write_bytes(packet * 8)
        samples = array.array("f", rig.example("pcm", name))
        _coupled_samples(samples, reference, gain, ratio)
        rig.example("seek", name)
    print("Enhanced coupling, gain ratios and coordinate reuse OK")


def _stereo_rates(rig, codec):
    for hz in (32000,44100,48000):
        name=f"pair-{hz}.{codec}"
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.5*sin(440*2*PI*t)|"
            f"0.3*sin(660*2*PI*t):s={hz}:d=0.6",
            "-c:a",
            codec,
            "-b:a",
            "192k",
            name,
        )
        rig.compare_audio(name)
        rig.example("seek",name)
    return name


def _stereo_streams(rig, codec, name):
    for fmt in ("matroska","mpegts"):
        mux=codec+"."+fmt
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=160x120:d=0.6",
            "-i",
            name,
            "-c:v",
            "libx264",
            "-bf",
            "0",
            "-c:a",
            "copy",
            "-f",
            fmt,
            mux,
        )
        rig.example("seek",mux)


def _surround(rig, codec):
    surround="six."+codec
    rig.ff(
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=sin(440*2*PI*t)*0.4:s=48000:d=0.6",
        "-ac",
        "6",
        "-b:a",
        "448k",
        "-c:a",
        codec,
        surround,
    )
    rig.example("seek",surround)


def hybrid_audio(rig):
    from hybrid import packet as hybrid_packet
    for snr,pointers in [
        (8,(6,3,1)),(9,(8,5,3)),(10,(8,7,5)),
        (15,(11,10,10)),(35,(19,19,19))
    ]:
        for mode in range(4 if snr==15 else 1):
            name=f"hybrid-{snr}-{mode}.eac3"
            (rig.root/name).write_bytes(hybrid_packet(snr,mode,pointers)*4)
            ref=array.array("f",rig.ff("-f","eac3","-i",name,"-f","f32le","-"))
            pcm=array.array("f",rig.example("pcm",name))[::2]
            assert len(pcm)==len(ref)==6144
            error=math.sqrt(sum((a-b)**2 for a,b in zip(pcm,ref))/len(ref))
            assert error<0.00002,(name,error)
            rig.example("seek",name)
    print("E-AC-3 adaptive hybrid transform, vector and all gain modes OK")
    for codec in ("ac3","eac3"):
        name = _stereo_rates(rig, codec)
        _stereo_streams(rig, codec, name)
        _surround(rig, codec)
