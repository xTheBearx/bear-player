"""WMA Lossless predictors, channel differences and cascades."""

import array
import math
import random
from struct import pack

from .lossless_impulses import difference as difference, impulses as impulses
from .wma_wave import block_alignment, framed_packets, wave_bytes, write_frames

RESETS = (0, 152, 280)


def _predictor_errors(rng, i, average, decay):
    reset = i in RESETS
    body = ""
    for j in range(512 - int(reset)):
        error = (
            rng.randint(-12, 12)
            if i != 280
            else (rng.randint(-15, 15) if j < 500 else 0)
        )
        k = max(0, ((average >> decay) + 1) // 2 - 1).bit_length()
        value = 2 * abs(error) - int(error < 0)
        body += "1" * (value >> k) + "0"
        if k:
            body += format(value % (1 << k), f"0{k}b")
        average += value - (average >> decay)
    return average, body


def _predictor_frames():
    # A continuous predictor chain crossing read windows and seek points.
    rng=random.Random(43)
    frames=[]
    for i in range(281):
        if i in (31,128,223):
            frames.append("00000000")
            continue
        if i in (65,255):
            frames.append("00011"+"01100"+"10110001"*256+"00")
            continue
        reset = i in RESETS
        body="0000100"
        if reset:
            decay=3 if i==152 else 0
            average=0
            body=(
                "001"+"0"*5+"00000000011111"
                +f"{decay:03b}"+"00000000"+"0100"+"0"*32
            )
        average, errors = _predictor_errors(rng, i, average, decay)
        frames.append(body + errors + "00")
    stride=(len(frames[-1])+30+7)//8
    width=(stride*8).bit_length()
    spare=stride*8-6-2*width-len(frames[-1])
    assert 0<=spare<=8
    frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
    return frames, stride, width


def _predictor_history(rig, fmt, frames, stride):
    data = framed_packets(frames, stride)
    wave = wave_bytes(fmt, data)
    (rig.root/"chain.wav").write_bytes(wave)
    rig.ff("-i","chain.wav","-c","copy","-packet_size","1024","chain.wma")
    ref=array.array("f",rig.ff("-i","chain.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","chain.wav"))
    assert len(ref)==len(frames)*512
    assert actual[::2]==actual[1::2]==ref
    assert actual.tobytes()==rig.example("pcm","chain.wma")
    rig.example("seek","chain.wav","chain.wma")
    print("WMA Lossless continuation, predictor checkpoints and resets OK")
    return ref


def _trimmed_packets(frames, stride, width):
    trims={0:13,15:31,65:17,126:510,127:511,152:41,255:9,279:249}
    data=bytearray()
    for i,body in enumerate(frames):
        if i in trims:
            body="111"+f"{i:010b}1{trims[i]:010b}"+body[2:]
        packet = (
            f"{i % 16:04b}00"
            + "0" * width
            + format(width + len(body), f"0{width}b")
            + body
        )
        assert len(packet)<=stride*8
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    return trims, data


def _check_trim(rig, frames, trims, ref):
    expected=array.array("f")
    for i in range(len(frames)):
        expected.extend(ref[i*512:(i+1)*512-trims.get(i,0)])
    assert expected.tobytes()==rig.ff("-i","trim.wav","-f","f32le","-")
    actual=array.array("f",rig.example("pcm","trim.wav"))
    assert actual[::2]==actual[1::2]==expected
    assert actual.tobytes()==rig.example("pcm","trim.wma")
    rig.example("seek","trim.wav","trim.wma")
    print(
        "WMA Lossless trimmed duration, predictor history and random seeks OK"
    )
    return expected


def _drop_wave(frames, fmt, data):
    stride = block_alignment(fmt)
    width = (stride * 8).bit_length()
    # Fully suppressed frames leave even the predictor state untouched.
    # Check the following samples against an independent decode.
    off=126*stride
    body="0101"+f"{512:010b}"+frames[126][2:]
    packet="111000"+"0"*width+format(width+len(body),f"0{width}b")+body
    assert len(packet)<=stride*8
    data[off : off + stride] = int(packet.ljust(stride * 8, "0"), 2).to_bytes(
        stride, "big"
    )
    return wave_bytes(fmt, data)


def _check_drop(rig, wave, expected):
    (rig.root/"drop.wav").write_bytes(wave)
    reference=array.array("f",rig.ff("-i","drop.wav","-f","f32le","-"))
    assert len(reference)==len(expected)-2
    actual=array.array("f",rig.example("pcm","drop.wav"))
    assert actual[::2]==actual[1::2]==reference
    rig.example("seek","drop.wav")
    print("WMA Lossless fully suppressed predictive frame OK")


def predictor(rig):
    frames, stride, width = _predictor_frames()
    fmt = pack(
        "<HHIIHHHHIIII", 0x163, 1, 8000, stride*8000//512, stride, 16,
        18, 16, 4, 0, 0, 64,
    )
    ref = _predictor_history(rig, fmt, frames, stride)

    # Partially trimmed frames still feed the full predictor history. Cover both
    # position flags, a reset and a partial tail.
    trims, data = _trimmed_packets(frames, stride, width)
    wave = wave_bytes(fmt, data)
    (rig.root/"trim.wav").write_bytes(wave)
    rig.ff("-i","trim.wav","-c","copy","-packet_size","1024","trim.wma")
    expected = _check_trim(rig, frames, trims, ref)
    _check_drop(rig, _drop_wave(frames, fmt, data), expected)


def _stereo_errors(rng, i, means, c):
    reset = i % 5 == 0
    body = ""
    for j in range(512 - int(reset)):
        error = (
            rng.randint(-12, 12)
            if i != 19
            else (rng.randint(-15, 15) if j < 496 else 0)
        )
        k = max(0, means[c] - 1).bit_length()
        value = 2 * abs(error) - int(error < 0)
        body += "1" * (value >> k) + "0"
        if k:
            body += format(value % (1 << k), f"0{k}b")
        means[c] = abs(error)
    return body


def _stereo_predictors(rng,channels,depth):
    frames=[]
    for i in range(20):
        reset=i%5==0
        body="000"
        if reset:
            body="0010001"+f"{i:04b}110100"
            body+="".join("000"+f"{c+1:07b}"+"1111" for c in range(channels))
            body+="0"*11
            means=[0]*channels
        active="".join("0" if i%5==2 and c==1 else "1" for c in range(channels))
        body+="0"+active+"0"
        for c in range(channels):
            if active[c]=="0":
                continue
            body+="0"
            if reset:
                body+="0"*depth+format(c+4,f"0{depth}b")
            body += _stereo_errors(rng, i, means, c)
        frames.append(body+"00")
    return frames


def _check_stereo(stem, mask, actual, ref):
    channels = mask.bit_count()
    assert len(ref)==channels*512*20 and len(actual)==2*512*20
    speakers=[1<<i for i in range(11) if mask&(1<<i)]
    for side,route in enumerate((0x314,0x524)):
        extra=[c for c,bit in enumerate(speakers) if bit&route]
        for j,v in enumerate(actual[side::2]):
            start=j*channels
            target = ref[start + side] + sum(
                ref[start + c] for c in extra
            ) / math.sqrt(2)
            assert abs(target-v)<2e-8,(stem,side,j,target,v)


def stereo(rig):

    # Recover all predictors before folding to stereo. In particular,
    # an LFE plane can affect other channels even though its mix is zero.
    for channels,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        stem=f"cross-{channels}"
        depth=16 if channels%2 else 24
        rng=random.Random(774+channels)
        frames=_stereo_predictors(rng,channels,depth)
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=12
        frames[-1]=frames[-1][:-12]+"10"*spare+"0"*(12-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,channels,8000,stride*8000//512,stride,
                 depth,18,depth,mask,0,0,64)
        write_frames(rig, stem, fmt, frames)
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        _check_stereo(stem, mask, actual, ref)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print(
        "WMA Lossless cross-channel prediction for "
        "three through eight speakers OK"
    )


def _cascade_header(i,joint,mode):
    body="00100100" if joint else "00100000"
    if mode=="cross":
        body="00100"+str(int(joint))+"1"+f"{i//2:04b}"+"110000"
    elif mode=="delta":
        body="00101"+str(int(joint))+"0"*10
    elif mode in ("fixed","both"):
        order=2+i//2
        shift=8+i//4
        body="00101"+str(int(joint))+str(int(mode=="both"))
        body+=f"{order-1:04b}{shift:04b}"
        body+="".join(format(1+j*3,f"0{shift}b") for j in range(order))
        if mode=="both":
            body+="001011010"
        body+="0"
    elif mode in ("seed","seed-eight"):
        body="00100001"
    elif mode=="seed-cross":
        # Six prior stereo pairs for each channel and the
        # current left value for the right channel.
        body="0010011"+"00101101"+"1"+"1110"
        body+="".join(format((37*j-389)%65536,"016b") for j in range(25))
        body+="1"
    return body


def _cascade_orders(i,base,joint,mode):
    body=""
    for count in (1+i//4,8-i//4):
        body+=f"{count-1:03b}"
        body+="".join(f"{j+base:07b}" for j in range(count))
        body+="".join(f"{15-j%2:04b}" for j in range(count))
        if mode.startswith("seed"):
            for j in range(count):
                order=8*(j+base+1)
                width=6+j
                body+=format(1,f"0{(order-1).bit_length()}b")+f"{width-2:04b}"
                body+=format(1+j,f"0{width}b")+format((1<<width)-1,f"0{width}b")
    body+="00000000010" if joint and i<16 else "00000000000"
    return body


def _cascade_errors(rng,means,c,params):
    n,reset,i,peak=params
    body=""
    for j in range(n-int(reset)):
        error=rng.randint(-100,100) if i!=31 else (
            rng.randint(-peak,peak) if j<n-12 else 0)
        k=max(0,means[c]-1).bit_length()
        value=2*abs(error)-int(error<0)
        q=value>>k
        if q>=32:
            size=max(1,(q-32).bit_length())
            body+="1"*32+"0"+f"{size-1:05b}{q-32:0{size}b}"
        else:
            body+="1"*q+"0"
        if k:
            body+=format(value%(1<<k),f"0{k}b")
        means[c]=abs(error)
    return body


def _cascade_position(i, c, n):
    body = ""
    if (i + c) % 3 == 0:
        position = (0, n // 2, n - 1)[i // 3 % 3] if c == 0 else (i * 13) % n
        body += "1" + format(position, f"0{n.bit_length() - 1}b")
    else:
        body += "0"
    return body


def _cascade_reset(i, c, config):
    depth, joint, mode = config
    body = ""
    reset = i % 4 == 0
    if reset:
        initial = (
            -(2 ** (depth - 1) + 71)
            if mode == "plain" and joint and c and i == 24
            else 0
        )
        bits = depth + int(joint)
        body += "0" * depth + format(initial % (1 << bits), f"0{bits}b")
    return body


def _cascade_activity(i, joint, mode):
    if mode == "late" and i % 4 == 0:
        return ("01", "10", "00")[i // 4 % 3]
    if joint and i == 5:
        return "01"
    if joint and i == 10:
        return "10"
    return "11"


def _cascade_frames(n, base, peak, config):
    _, joint, mode = config
    rng=random.Random(515)
    frames=[]
    for i in range(32):
        reset=i%4==0
        body="000"
        if reset:
            body=_cascade_header(i,joint,mode)
            body+=_cascade_orders(i,base,joint,mode)
            means=[0,0]
        active = _cascade_activity(i, joint, mode)
        body+="0"+active+"0"
        for c in range(2):
            if active[c]=="0":
                continue
            body += _cascade_position(i, c, n)
            body += _cascade_reset(i, c, config)
            body+=_cascade_errors(rng,means,c,(n,reset,i,peak))
        frames.append(body+"00")
    return frames


def _verify_cascade(rig, stem, frames, params):
    n, flags, depth = params
    stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
    width=(stride*8).bit_length()
    spare=stride*8-6-2*width-len(frames[-1])
    assert 0<=spare<=10
    frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
    fmt = pack(
        "<HHIIHHHHIIII", 0x163, 2, 8000, stride*8000//n, stride, depth,
        18, depth, 3, 0, 0, flags,
    )
    write_frames(rig, stem, fmt, frames)
    rig.ff(
        "-i", f"{stem}.wav", "-c", "copy",
        "-packet_size", "1024", f"{stem}.wma",
    )
    ref=rig.ff("-i",f"{stem}.wav","-f","f32le","-")
    assert len(ref)==len(frames)*n*2*4
    assert (
        ref
        == rig.example("pcm", f"{stem}.wav")
        == rig.example("pcm", f"{stem}.wma")
    )
    rig.example("seek",f"{stem}.wav",f"{stem}.wma")


CASCADES = [
    (512, 64, 1, 180, 24, False, "plain"),
    (128, 70, 23, 4000, 24, False, "plain"),
    (512, 64, 0, 180, 16, False, "eight"),
    (128, 70, 0, 4000, 24, True, "eight"),
    (512, 64, 0, 240, 16, False, "seed-eight"),
    (512, 64, 1, 180, 24, False, "late"),
    (128, 70, 1, 4000, 24, True, "late"),
    (512, 64, 1, 180, 16, True, "plain"),
    (128, 70, 23, 4000, 24, True, "plain"),
    (512, 64, 1, 180, 24, False, "cross"),
    (512, 64, 1, 180, 24, True, "cross"),
    (512, 64, 1, 180, 24, False, "delta"),
    (512, 64, 1, 180, 24, True, "delta"),
    (512, 64, 1, 180, 24, False, "fixed"),
    (512, 64, 1, 180, 24, True, "both"),
    (512, 64, 1, 240, 16, False, "seed"),
    (512, 64, 1, 450, 24, True, "seed-cross"),
]


def cascade(rig):
    # Unequal cascades in the two channels, including orders that leave
    # a partially filled delay line at the first continuation.
    for n, flags, base, peak, depth, joint, mode in CASCADES:
        stem=f"cascade-{n}-{joint}-{mode}"
        config = depth, joint, mode
        params = n, flags, depth
        frames = _cascade_frames(n, base, peak, config)
        _verify_cascade(rig, stem, frames, params)
        print(
            f"WMA Lossless {depth}-bit stereo cascades, {n} samples, "
            f"joint={joint}, {mode} OK"
        )
