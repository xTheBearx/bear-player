"""WMA Lossless predictors, channel differences and cascades."""

import array
import math
import random
from struct import pack

from .wma_wave import wave_bytes, write_frames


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
        reset=i in (0,152,280)
        body="0000100"
        if reset:
            decay=3 if i==152 else 0
            average=0
            body=(
                "001"+"0"*5+"00000000011111"
                +f"{decay:03b}"+"00000000"+"0100"+"0"*32
            )
        for j in range(512-int(reset)):
            error = (
                rng.randint(-12, 12)
                if i != 280
                else (rng.randint(-15, 15) if j < 500 else 0)
            )
            k=max(0,((average>>decay)+1)//2-1).bit_length()
            value=2*abs(error)-int(error<0)
            body+="1"*(value>>k)+"0"
            if k:
                body+=format(value%(1<<k),f"0{k}b")
            average+=value-(average>>decay)
        frames.append(body+"00")
    stride=(len(frames[-1])+30+7)//8
    width=(stride*8).bit_length()
    spare=stride*8-6-2*width-len(frames[-1])
    assert 0<=spare<=8
    frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
    return frames, stride, width


def predictor(rig):
    frames, stride, width = _predictor_frames()
    fmt = pack(
        "<HHIIHHHHIIII", 0x163, 1, 8000, stride*8000//512, stride, 16,
        18, 16, 4, 0, 0, 64,
    )
    data=bytearray()
    for i,body in enumerate(frames):
        packet=(
            f"{i%16:04b}00"+"0"*width
            +format(width+len(body),f"0{width}b")+body
        )
        assert len(packet)<=stride*8,(i,len(packet),stride*8)
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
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

    # Partially trimmed frames still feed the full predictor history. Cover both
    # position flags, a reset and a partial tail.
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
    wave = wave_bytes(fmt, data)
    (rig.root/"trim.wav").write_bytes(wave)
    rig.ff("-i","trim.wav","-c","copy","-packet_size","1024","trim.wma")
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

    # Fully suppressed frames leave even the predictor state untouched.
    # Check the following samples against an independent decode.
    off=126*stride
    body="0101"+f"{512:010b}"+frames[126][2:]
    packet="111000"+"0"*width+format(width+len(body),f"0{width}b")+body
    assert len(packet)<=stride*8
    data[off : off + stride] = int(packet.ljust(stride * 8, "0"), 2).to_bytes(
        stride, "big"
    )
    wave = wave_bytes(fmt, data)
    (rig.root/"drop.wav").write_bytes(wave)
    reference=array.array("f",rig.ff("-i","drop.wav","-f","f32le","-"))
    assert len(reference)==len(expected)-2
    actual=array.array("f",rig.example("pcm","drop.wav"))
    assert actual[::2]==actual[1::2]==reference
    rig.example("seek","drop.wav")
    print("WMA Lossless fully suppressed predictive frame OK")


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
            for j in range(512-int(reset)):
                error = (
                    rng.randint(-12, 12)
                    if i != 19
                    else (rng.randint(-15, 15) if j < 496 else 0)
                )
                k=max(0,means[c]-1).bit_length()
                value=2*abs(error)-int(error<0)
                body+="1"*(value>>k)+"0"
                if k:
                    body+=format(value%(1<<k),f"0{k}b")
                means[c]=abs(error)
        frames.append(body+"00")
    return frames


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
        write_frames(rig,stem,fmt,frames,stride)
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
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
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print(
        "WMA Lossless cross-channel prediction for "
        "three through eight speakers OK"
    )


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
        frames=[]
        cases = (
            range(16)
            if mode.endswith("-width")
            else (8192, 16384, 32767, 32768) * 2
        )
        for i,weight in enumerate(cases):
            first=7000000 if i<4 else -7000000
            stage="00000000011111"
            if mode.endswith("-width"):
                # One reset per shift. The width field is absent at shift
                # zero. At higher shifts send a nonzero width code.
                first=1024
                field="" if i==0 else format(1,f"0{i.bit_length()}b")
                if mode=="cross-width":
                    seeds="01"+"00" if i==0 else "001"+"000"
                    body="0010001"+"0000"+f"{i:04b}"+"1"+field+seeds+"0"
                else:
                    body="00100001"
                    stage = (
                        "0000000001"
                        + f"{i:04b}"
                        + "0000"
                        + field
                        + ("01" if i == 0 else "001")
                    )
            elif mode=="cross":
                # Two previous samples, signed 16-bit seeds, no stage seeds.
                body="0010001"+"00001111"+"11110"+f"{weight:016b}"+"0"*16+"0"
            elif mode=="stage":
                # One explicit 17-bit seed for the 16-tap adaptive stage.
                body="00100001"
                stage+="00001111"+f"{weight:017b}"
            else:
                coefficients=[weight] if mode=="fixed" else [weight,16384]
                body="0010100"+f"{len(coefficients)-1:04b}1111"
                body+="".join(f"{k-1:015b}" for k in coefficients)+"0"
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
        data=bytearray()
        for i,body in enumerate(frames):
            packet = (
                f"{i % 16:04b}00"
                + "0" * width
                + format(width + len(body), f"0{width}b")
                + body
            )
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave = wave_bytes(fmt, data)
        (rig.root/f"{stem}.wav").write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==512*len(frames) and len(actual)==2*len(ref)
        assert actual[::2]==actual[1::2]==ref,mode
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        print(f"WMA Lossless 24-bit {mode} predictor accumulator and seeks OK")


def difference(rig):
    # A first difference may be one bit wider than either PCM endpoint.
    # The two adaptive stages see a silent history immediately before
    # each step. The final unit-coefficient filter integrates the delta.
    for depth in (16,24):
        for cross in (False,True):
            stem=f"lossless-step-{depth}-{cross}"
            frames=[]
            expected=array.array("f")
            for i in range(19):
                reset=i%3!=1
                sign=1 if (i//3)%2 else -1
                first=sign*3*(1<<(depth-3))
                if reset:
                    body="001010"+str(int(cross))+"0"*8
                    if cross:
                        body+="000011110"
                    body+="0"+"001"+"0000001"*2+"1111"*2+"0"*11
                    body+="0100"+"0"*depth+format(first%(1<<depth),f"0{depth}b")
                else:
                    body="0000100"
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
            stride=(6+20+len(frames[-1]))//8
            assert (stride*8).bit_length()==10
            fmt = pack(
                "<HHIIHHHHIIII", 0x163, 1, 8000, stride*8000//512, stride,
                depth, 18, depth, 4, 0, 0, 64,
            )
            data=bytearray()
            for i,body in enumerate(frames):
                packet=f"{i%16:04b}00"+"0"*10+f"{len(body)+10:010b}"+body
                assert len(packet)<=stride*8
                data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
            wave = wave_bytes(fmt, data)
            (rig.root / (stem + ".wav")).write_bytes(wave)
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


def _cascade_frames(n,base,peak,depth,joint,mode):
    rng=random.Random(515)
    frames=[]
    for i in range(32):
        reset=i%4==0
        body="000"
        if reset:
            body=_cascade_header(i,joint,mode)
            body+=_cascade_orders(i,base,joint,mode)
            means=[0,0]
        active="01" if joint and i==5 else "10" if joint and i==10 else "11"
        if mode=="late" and i%4==0:
            active=("01","10","00")[i//4%3]
        body+="0"+active+"0"
        for c in range(2):
            if active[c]=="0":
                continue
            if (i+c)%3==0:
                position=(0,n//2,n-1)[i//3%3] if c==0 else (i*13)%n
                body+="1"+format(position,f"0{n.bit_length()-1}b")
            else:
                body+="0"
            if reset:
                initial = (
                    -(2 ** (depth - 1) + 71)
                    if mode == "plain" and joint and c and i == 24
                    else 0
                )
                bits=depth+int(joint)
                body+="0"*depth+format(initial%(1<<bits),f"0{bits}b")
            body+=_cascade_errors(rng,means,c,(n,reset,i,peak))
        frames.append(body+"00")
    return frames


def cascade(rig):
    # Unequal cascades in the two channels, including orders that leave
    # a partially filled delay line at the first continuation.
    for n,flags,base,peak,depth,joint,mode in [
            (512,64,1,180,24,False,"plain"),(128,70,23,4000,24,False,"plain"),
            (512,64,0,180,16,False,"eight"),
            (128,70,0,4000,24,True,"eight"),
            (512,64,0,240,16,False,"seed-eight"),
            (512,64,1,180,24,False,"late"),
            (128,70,1,4000,24,True,"late"),
            (512,64,1,180,16,True,"plain"),(128,70,23,4000,24,True,"plain"),
            (512,64,1,180,24,False,"cross"),
            (512,64,1,180,24,True,"cross"),
            (512,64,1,180,24,False,"delta"),
            (512,64,1,180,24,True,"delta"),
            (512,64,1,180,24,False,"fixed"),
            (512,64,1,180,24,True,"both"),
            (512,64,1,240,16,False,"seed"),
            (512,64,1,450,24,True,"seed-cross")]:
        stem=f"cascade-{n}-{joint}-{mode}"
        frames=_cascade_frames(n,base,peak,depth,joint,mode)
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=10
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt = pack(
            "<HHIIHHHHIIII", 0x163, 2, 8000, stride*8000//n, stride, depth,
            18, depth, 3, 0, 0, flags,
        )
        write_frames(rig,stem,fmt,frames,stride)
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
        print(
            f"WMA Lossless {depth}-bit stereo cascades, {n} samples, "
            f"joint={joint}, {mode} OK"
        )
