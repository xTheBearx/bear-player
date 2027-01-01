"""WMA Lossless literal frames, window sizes and adaptive PCM."""

import array
import math
import random
from struct import pack
from .wma_wave import WmaFormat, padded_frames, wave_bytes, write_frames


def _literal_continuations(rig):
    # The same packet index drives WMA Lossless. Each 16-bit mono
    # block exceeds one packet, leaving zero fill after its final bits.
    # Trim selected tails to check that padding never advances the clock.
    bodies=[]
    expected=array.array("f")
    for i in range(36):
        values=[(i*83+j*37)%65536-32768 for j in range(512)]
        trim=(i*73)%512
        expected.extend(x/32768 for x in values[:512-trim] for _ in range(2))
        body=f"0101{trim:010b}010"
        bodies.append(body+"".join(f"{x%65536:016b}" for x in values)+"00")
    assert padded_frames(
        rig, "lossless-fill", WmaFormat(1, 1024, 0x163, 8000), bodies
    )==expected.tobytes()
    print("WMA Lossless padded continuations with tail trims OK")


def _literal_channels(i, ch, half, n):
    channels = []
    for c in range(ch):
        values = [-half, half - 1, 0, -1] + [
            ((j * 719 + i * 103 + c * 71) % (2 * half)) - half
            for j in range(n - 4)
        ]
        channels.append(values)
    return channels


def _literal_payload(depth, n, ch, stride):
    width = (stride*8).bit_length()
    data=bytearray()
    expected=array.array("f")
    for i in range(21):
        shift=i%6
        bits=depth-shift
        half=1<<(bits-1)
        channels = _literal_channels(i, ch, half, n)
        trim=n//3 if i==20 else 0
        for l,r in zip(channels[0][:n-trim],channels[-1][:n-trim]):
            expected.extend((l/half,r/half))
        prefix="0101"+format(trim,f"0{n.bit_length()}b") if trim else "00"
        body=prefix+"01"+("0" if not shift else "1"+f"{shift:05b}")
        body+="".join(format(x%(2*half),f"0{bits}b")
                      for values in channels for x in values)+"00"
        packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    return data, expected


def literal(rig):
    _literal_continuations(rig)
    # WMA Lossless literal blocks have no priming frame. Compare directly
    # to the known source values, including both signed extrema.
    for rate,n,ch,depth,flags in [
        (8000,512,1,16,64),(22050,1024,2,16,64),(44100,2048,1,24,64),
        (48000,2048,2,24,64),(96000,4096,2,16,64),(96000,8192,1,24,66),
        (22050,512,2,24,68),(8000,128,2,16,70),
        (9000,512,1,16,64),(16001,1024,1,16,64),(22051,2048,2,16,64),
        (37800,2048,1,24,64),(48001,4096,1,24,64),(96001,8192,1,16,64)]:
        stem=f"lossless-raw-{rate}-{flags}"
        stride=n*ch*depth//8+32
        fmt = pack(
            "<HHIIHHHHIIII", 0x163, ch, rate, stride*rate//n, stride,
            depth, 18, depth, 4 if ch == 1 else 3, 0, 0, flags,
        )
        data, expected = _literal_payload(depth, n, ch, stride)
        wave = wave_bytes(fmt, data)
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        for ext in (".wav",".wma"):
            assert rig.example("pcm",stem+ext)==expected.tobytes(),(stem,ext)
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Lossless literal blocks, omitted low bits and indexed seeks OK")


def windows(rig):
    _unprefixed(rig)
    _surround_windows(rig)


def _unprefixed_stream(n, capacity):
    expected=array.array("f")
    stream=""
    starts=[]
    for i in range(21):
        trim=917 if i==20 else 0
        values=[(j*719+i*103)%65536-32768 for j in range(n)]
        for value in values[:n-trim]:
            expected.extend((value/32768,)*2)
        starts.append(len(stream))
        body = (
            "11111"
            + f"{i:08b}"
            + ("101" + f"{trim:012b}" if trim else "0")
            + "010"
        )
        body+="".join(f"{x%65536:016b}" for x in values)
        more = (
            i < 20
            and (len(stream) + len(body) + 1) // capacity
            == len(stream) // capacity
        )
        stream+=body+str(int(more))
    return expected, stream, starts


def _unprefixed(rig):
    # Windows 0x1a1 carries a DRC byte, then the trim flags and tiles
    # without any frame length. Pack the same signal at three strides
    # to exercise full continuations, multiple starts and a final trim.
    for stride in (1100, 5000, 10000):
        n=2048
        width=(8*stride).bit_length()
        capacity=8*stride-6-width
        fmt = pack(
            "<HHIIHHHHIIII", 0x163, 1, 44100, 88200, stride, 16,
            18, 16, 4, 0, 0, 0x1a1,
        )
        expected, stream, starts = _unprefixed_stream(n, capacity)
        data=bytearray()
        for i,pos in enumerate(range(0,len(stream),capacity)):
            carry=next((x-pos for x in starts if pos<=x<pos+capacity),capacity)
            packet=f"{i%16:04b}10"+f"{carry:0{width}b}"+stream[pos:pos+capacity]
            data+=int(packet.ljust(stride*8,"1"),2).to_bytes(stride,"big")
        wave = wave_bytes(fmt, data)
        name=f"lossless-unprefixed-{stride}.wav"
        (rig.root/name).write_bytes(wave)
        assert rig.example("pcm",name)==expected.tobytes(),stride
        rig.example("seek",name)
    print("WMA Lossless unprefixed packet groups and trimmed seeks OK")


def _surround_frames(mask, n, width):
    expected=array.array("f")
    order=[j for j in range(11) if mask>>j&1]
    frames=[]
    for i in range(20):
        values={k:(i+1)*(k+31)*(-1)**k for k in order}
        l=values[0]+sum(values.get(k,0) for k in (2,4,8,9))/math.sqrt(2)
        r=values[1]+sum(values.get(k,0) for k in (2,5,8,10))/math.sqrt(2)
        expected.extend([l/32768,r/32768]*n)
        body = (
            "00010"
            + "".join(f"{values[k] % 65536:016b}" * n for k in order)
            + "00"
        )
        frames.append(f"{len(body)+width:0{width}b}"+body)
    return frames, expected


def _pack_surround(data, frames, stride, width):
    # Pack frames across packet boundaries and terminate on the last tail.
    payload=8*stride-6-width
    remaining=""
    seq=0
    while frames or remaining:
        content=remaining
        carry=len(remaining)
        while frames and len(content)<payload:
            item=frames.pop(0)
            if frames and len(content)+len(item)<payload:
                item=item[:-1]+"1"
            content+=item
        remaining=content[payload:]
        packet = (
            f"{seq % 16:04b}00"
            + format(carry, f"0{width}b")
            + content[:payload]
        )
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        seq+=1


def _surround_windows(rig):
    # Split consecutive literal blocks. A packet can also
    # carry the following frame. Check the first and last PCM samples.
    for ch,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        stem=f"lossless-surround-{ch}"
        n=512
        stride=n*ch*2+128
        width=(stride*8).bit_length()
        fmt = pack(
            "<HHIIHHHHIIII", 0x163, ch, 8000, stride*8000//n, stride, 16,
            18, 16, mask, 0, 0, 64,
        )
        data=bytearray()
        frames, expected = _surround_frames(mask, n, width)
        _pack_surround(data, frames, stride, width)
        wave = wave_bytes(fmt, data)
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==len(expected),stem
        assert max(abs(a-b) for a,b in zip(actual,expected))<1e-7,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print(
        "WMA Lossless packet continuations and multichannel speaker routing OK"
    )


def _adaptive_errors(rng,n,peak,decay):
    body=""
    average=peak<<(decay+1)
    for j in range(n-1):
        error=0 if j%127==0 or j>=n-10 else rng.randint(-peak,peak)
        k=max(0,((average>>decay)+1)//2-1).bit_length()
        value=abs(error)*2-int(error<0)
        q=value>>k
        if q<32:
            body+="1"*q+"0"
        else:
            extra=max(1,(q-32).bit_length())
            body+="1"*32+"0"+f"{extra-1:05b}"+format(q-32,f"0{extra}b")
        if k:
            body+=format(value%(1<<k),f"0{k}b")
        average+=value-(average>>decay)
    return body


def _check_adaptive_channels(stem, actual, ref, ch):
    if ch<=2:
        assert all(x==ref[j//2*ch+j%ch] for j,x in enumerate(actual)),stem
    else:
        for j in range(0,len(ref),ch):
            l,r,center,lfe,bl,br=ref[j:j+ch]
            k=2*(j//ch)
            assert abs(actual[k]-l-(center+bl)/math.sqrt(2))<1e-7
            assert abs(actual[k+1]-r-(center+br)/math.sqrt(2))<1e-7


def _adaptive_header(i, ch):
    header="001"+"0"*5
    if ch==6 and i==5:
        # Two prior six-channel samples and the current
        # sample's earlier channels, in speaker order.
        header="0010001"+"00001111"+"1"+"0110"
        header += "".join(
            format((j * 17) % 39, "08b")
            for j in range(12 * ch + ch * (ch - 1) // 2)
        )
        header+="0"
    for c in range(ch):
        order=16+8*((i+c)%31)
        header+="000"+f"{order//8-1:07b}{15-c%2:04b}"
    return header


def _adaptive_frames(ch, depth, n):
    rng=random.Random(188)
    frames=[]
    for i in range(35):
        header = _adaptive_header(i, ch)
        active=0 if i==8 else 1 if i==4 else (1<<ch)-1
        decay=i%8
        factor=[1,2,3,5,7,10,16,256][decay]
        omitted=(i//8)%3 if decay else 0
        body=header+f"{decay:03b}{factor-1:08b}0{active:0{ch}b}"
        body+=("1"+f"{omitted:05b}") if omitted else "0"
        for c in range(ch):
            if not active&(1<<(ch-1-c)):
                continue
            peak=max(1,(800 if depth==16 else 90000)//(factor<<omitted))
            initial=rng.randint(-peak,peak)
            body += (
                "0"
                + f"{peak:0{depth}b}"
                + format(initial % (1 << depth), f"0{depth}b")
            )
            body+=_adaptive_errors(rng,n,peak,decay)
        frames.append(body+"00")
    return frames


def _fit_packet(frames):
    # Fill the last packet exactly. Trailing padding at EOF can be
    # mistaken for a partial frame by the reference decoder.
    longest=max(range(len(frames)),key=lambda i:len(frames[i]))
    frames[-1],frames[longest]=frames[longest],frames[-1]
    stride=len(frames[-1])//8
    while True:
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        if spare>=0:
            break
        stride+=1
    assert longest%8==0
    assert frames[-1].endswith("0"*10) and spare<=8
    frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
    return stride


def adaptive(rig):
    # Single-stage adaptive prediction. Each frame resets the filter.
    # The input includes inactive channels, both signs, initial scale
    # changes and a large jump after zero to exercise the escape code.
    for rate,n,ch,depth,mask in [(8000,512,1,16,4),(22050,1024,2,24,3),
                                  (44100,2048,1,24,4),(8000,512,6,16,63)]:
        stem=f"lossless-pred-{rate}-{ch}"
        frames = _adaptive_frames(ch, depth, n)
        stride = _fit_packet(frames)
        fmt = pack(
            "<HHIIHHHHIIII", 0x163, ch, rate, stride*rate//n, stride, depth,
            18, depth, mask, 0, 0, 64,
        )
        write_frames(rig, stem, fmt, frames)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual) == 70 * n and len(ref) == 35 * n * ch, stem
        _check_adaptive_channels(stem, actual, ref, ch)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    rig.check_modes(stem+".wma", "lossless-prediction")
    print(
        "WMA Lossless adaptive prediction, inactive channels and "
        "indexed seeks OK"
    )
