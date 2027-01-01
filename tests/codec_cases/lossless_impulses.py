"""WMA Lossless seeded impulses and signed deltas at the PCM extremes."""

import array
from struct import pack

from .wma_wave import write_frames


def _width_seed(i, mode, stage):
    # One reset per shift. The width field is absent at shift
    # zero. At higher shifts send a nonzero width code.
    first = 1024
    field = "" if i == 0 else format(1, f"0{i.bit_length()}b")
    if mode == "cross-width":
        seeds = "01" + "00" if i == 0 else "001" + "000"
        body = "0010001" + "0000" + f"{i:04b}" + "1" + field + seeds + "0"
    else:
        body = "00100001"
        stage = (
            "0000000001"
            + f"{i:04b}"
            + "0000"
            + field
            + ("01" if i == 0 else "001")
        )
    return first, body, stage


def _impulse_seed(i, mode, weight):
    first = 7000000 if i < 4 else -7000000
    stage = "00000000011111"
    if mode.endswith("-width"):
        first, body, stage = _width_seed(i, mode, stage)
    elif mode == "cross":
        # Two previous samples, signed 16-bit seeds, no stage seeds.
        body = (
            "0010001" + "00001111" + "11110" + f"{weight:016b}" + "0" * 16 + "0"
        )
    elif mode == "stage":
        # One explicit 17-bit seed for the 16-tap adaptive stage.
        body = "00100001"
        stage += "00001111" + f"{weight:017b}"
    else:
        coefficients = [weight] if mode == "fixed" else [weight, 16384]
        body = "0010100" + f"{len(coefficients) - 1:04b}1111"
        body += "".join(f"{k - 1:015b}" for k in coefficients) + "0"
    return first, body, stage


def _impulse_frames(mode):
    frames=[]
    cases = (
        range(16)
        if mode.endswith("-width")
        else (8192, 16384, 32767, 32768) * 2
    )
    for i,weight in enumerate(cases):
        first, body, stage = _impulse_seed(i, mode, weight)
        body+=stage+"0"*11+"0100"+"0"*24
        body+=format(first%2**24,"024b")
        # A signed unit residual moves each extreme seed across the
        # 16-bit boundary before the third sample is reconstructed.
        if mode in ("cross","stage") and i in (2,3):
            body+=("110" if i==2 else "10")+"0"*510
        else:
            body+="0"*511
        frames.extend([body+"00","0000100"+"0"*512+"00"])
    # End on a reset so all frames fit the same packet size.
    frames.pop()
    return frames


def _write_impulses(rig, stem, frames):
    width=max(map(len,frames)).bit_length()
    stride=(6+2*width+max(map(len,frames))+7)//8
    assert width==(stride*8).bit_length()
    spare=stride*8-6-2*width-len(frames[-1])
    # Each -1 residual with a zero Rice parameter occupies one extra bit.
    frames[-1]=frames[-1][:-2-spare]+"10"*spare+"00"
    fmt = pack(
        "<HHIIHHHHIIII", 0x163, 1, 8000, stride*8000//512, stride, 24,
        18, 24, 4, 0, 0, 64,
    )
    write_frames(rig, stem, fmt, frames)


def impulses(rig):
    # High-amplitude 24-bit impulses exercise the prefilter accumulator before
    # the shift. The final reset ends exactly at a packet boundary.
    for mode in (
        "fixed",
        "fixed-pair",
        "cross",
        "stage",
        "cross-width",
        "stage-width",
    ):
        stem=f"wide-{mode}"
        frames = _impulse_frames(mode)
        _write_impulses(rig, stem, frames)
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==512*len(frames) and len(actual)==2*len(ref)
        assert actual[::2]==actual[1::2]==ref,mode
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        print(f"WMA Lossless 24-bit {mode} predictor accumulator and seeks OK")


def _delta_header(reset, cross, depth, first):
    if reset:
        body = "001010" + str(int(cross)) + "0" * 8
        if cross:
            body += "000011110"
        body += "0" + "001" + "0000001" * 2 + "1111" * 2 + "0" * 11
        body += (
            "0100" + "0" * depth + format(first % (1 << depth), f"0{depth}b")
        )
    else:
        body = "0000100"
    return body


def _difference_frames(depth, cross):
    frames=[]
    expected=array.array("f")
    for i in range(19):
        reset=i%3!=1
        sign=1 if (i//3)%2 else -1
        first=sign*3*(1<<(depth-3))
        body = _delta_header(reset, cross, depth, first)
        if i%3==0 and i!=18:
            frames.append(body+"0"*511+"00")
            expected.extend([sign*0.75]*512)
            continue
        folded=4*abs(first)-int(first>0)
        body+="0"*(511-int(reset))+"1"*32+"0"
        # Pad the escape integer with leading zeros so the last
        # frame ends flush with its packet.
        size=(folded-32).bit_length()
        size+=(-(6+2*10+len(body)+5+size+2))%8
        body+=f"{size-1:05b}"+format(folded-32,f"0{size}b")+"00"
        frames.append(body)
        expected.extend([sign*0.75]*511+[-sign*0.75])
    return frames, expected


def _write_differences(rig, stem, frames, depth):
    stride=(6+20+len(frames[-1]))//8
    assert (stride*8).bit_length()==10
    fmt = pack(
        "<HHIIHHHHIIII", 0x163, 1, 8000, stride*8000//512, stride,
        depth, 18, depth, 4, 0, 0, 64,
    )
    write_frames(rig, stem, fmt, frames)


def difference(rig):
    # A first difference may be one bit wider than either PCM endpoint.
    # The two adaptive stages see a silent history immediately before
    # each step. The final unit-coefficient filter integrates the delta.
    for depth in (16,24):
        for cross in (False,True):
            stem=f"lossless-step-{depth}-{cross}"
            frames, expected = _difference_frames(depth, cross)
            _write_differences(rig, stem, frames, depth)
            assert (
                rig.ff("-i", stem + ".wav", "-f", "f32le", "-")
                == expected.tobytes()
            ), stem
            rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
            actual=array.array("f",rig.example("pcm",stem+".wav"))
            assert actual[::2]==actual[1::2]==expected,stem
            assert actual.tobytes()==rig.example("pcm",stem+".wma")
            rig.example("seek",stem+".wav",stem+".wma")
    print(
        "WMA Lossless wide first differences across resets and continuations OK"
    )
