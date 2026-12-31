"""Lossless literal and predicted PCM with trimming and channel masks."""
import array
import math
import random
from struct import pack

from .professional import padded_frames


def _write_frames(rig,stem,fmt,frames,stride):
    width=(stride*8).bit_length()
    data=bytearray()
    for i,body in enumerate(frames):
        packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
        assert len(packet)<=stride*8
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)


def literal(rig):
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
    assert padded_frames(rig, "lossless-fill",1,1024,bodies,0x163,8000)==expected.tobytes()
    print("WMA Lossless padded continuations with tail trims OK")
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
        width=(stride*8).bit_length()
        fmt=pack("<HHIIHHHHIIII",0x163,ch,rate,stride*rate//n,stride,depth,18,depth,
                 4 if ch==1 else 3,0,0,flags)
        data=bytearray()
        expected=array.array("f")
        for i in range(21):
            shift=i%6
            bits=depth-shift
            half=1<<(bits-1)
            channels=[]
            for c in range(ch):
                values=[-half,half-1,0,-1]+[((j*719+i*103+c*71)%(2*half))-half for j in range(n-4)]
                channels.append(values)
            trim=n//3 if i==20 else 0
            for l,r in zip(channels[0][:n-trim],channels[-1][:n-trim]):
                expected.extend((l/half,r/half))
            prefix="0101"+format(trim,f"0{n.bit_length()}b") if trim else "00"
            body=prefix+"01"+("0" if not shift else "1"+f"{shift:05b}")
            body+="".join(format(x%(2*half),f"0{bits}b")
                          for values in channels for x in values)+"00"
            packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        for ext in (".wav",".wma"):
            assert rig.example("pcm",stem+ext)==expected.tobytes(),(stem,ext)
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Lossless literal blocks, omitted low bits and indexed seeks OK")


def windows(rig):
    _unprefixed(rig)
    _surround_windows(rig)


def _unprefixed(rig):
    # Windows 0x1a1 carries a DRC byte, then the trim flags and tiles
    # without any frame length. Pack the same signal at three strides
    # to exercise full continuations, multiple starts and a final trim.
    for stride in (1100, 5000, 10000):
        n=2048
        width=(8*stride).bit_length()
        capacity=8*stride-6-width
        fmt=pack("<HHIIHHHHIIII",0x163,1,44100,88200,stride,16,18,16,4,0,0,0x1a1)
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
        data=bytearray()
        for i,pos in enumerate(range(0,len(stream),capacity)):
            carry=next((x-pos for x in starts if pos<=x<pos+capacity),capacity)
            packet=f"{i%16:04b}10"+f"{carry:0{width}b}"+stream[pos:pos+capacity]
            data+=int(packet.ljust(stride*8,"1"),2).to_bytes(stride,"big")
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        name=f"lossless-unprefixed-{stride}.wav"
        (rig.root/name).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        assert rig.example("pcm",name)==expected.tobytes(),stride
        rig.example("seek",name)
    print("WMA Lossless unprefixed packet groups and trimmed seeks OK")


def _surround_windows(rig):
    # Split consecutive literal blocks. A packet can also
    # carry the following frame. Check the first and last PCM samples.
    for ch,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        stem=f"lossless-surround-{ch}"
        n=512
        stride=n*ch*2+128
        width=(stride*8).bit_length()
        fmt=pack("<HHIIHHHHIIII",0x163,ch,8000,stride*8000//n,stride,16,18,16,mask,0,0,64)
        data=bytearray()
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
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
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


def _check_adaptive_channels(stem,actual,ref,n,ch):
    assert len(actual)==70*n and len(ref)==35*n*ch,stem
    if ch<=2:
        assert all(x==ref[j//2*ch+j%ch] for j,x in enumerate(actual)),stem
    else:
        for j in range(0,len(ref),ch):
            l,r,center,lfe,bl,br=ref[j:j+ch]
            k=2*(j//ch)
            assert abs(actual[k]-l-(center+bl)/math.sqrt(2))<1e-7
            assert abs(actual[k+1]-r-(center+br)/math.sqrt(2))<1e-7


def adaptive(rig):
    # Single-stage adaptive prediction. Each frame resets the filter.
    # The input includes inactive channels, both signs, initial scale
    # changes and a large jump after zero to exercise the escape code.
    for rate,n,ch,depth,mask in [(8000,512,1,16,4),(22050,1024,2,24,3),
                                  (44100,2048,1,24,4),(8000,512,6,16,63)]:
        stem=f"lossless-pred-{rate}-{ch}"
        rng=random.Random(188)
        frames=[]
        for i in range(35):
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
        fmt=pack("<HHIIHHHHIIII",0x163,ch,rate,stride*rate//n,stride,depth,18,depth,mask,0,0,64)
        data=bytearray()
        for i,body in enumerate(frames):
            packet = (
                f"{i % 16:04b}00"
                + "0" * width
                + format(width + len(body), f"0{width}b")
                + body
            )
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        _check_adaptive_channels(stem,actual,ref,n,ch)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    rig.check_modes(stem+".wma", "lossless-prediction")
    print("WMA Lossless adaptive prediction, inactive channels and indexed seeks OK")


def _unit_samples(i,j,length,ch,reset):
    body=""
    for c in range(ch):
        if i==4:
            body+="1"+format(23,f"0{length.bit_length()-1}b")
        else:
            body+="0"
        if reset:
            body+="0"*16+format(i*113+j+c,"016b")
        for k in range(length-int(reset)):
            body+="0" if k>=length-12 else (
                "110" if i==34 else ("10","110","0")[(i+c+j+k)%3])
    return body


def _unit_sizes(i,units,ch,shift):
    first=1+i%units
    sizes=[first,units-first] if first<units else [units]
    if i%9==0 or i==34:
        sizes=[1]*units
    shared=ch==1 or i%2==0
    body=str(int(shared))
    left=units
    for size in sizes:
        if left>1:
            if not shared:body+="1"*ch
            body+=format(size-1,f"0{shift}b")
        left-=size
    return sizes,body


def _unit_block(i,j,sizes,dimensions):
    n,shift,ch=dimensions
    size=sizes[j]
    body=""
    length=size*(n>>shift)
    if i%7==2 and j==0 and len(sizes)>1 and size==1:
        body+="01101100"+"01101100"*(length*ch//2)
        return body
    reset=j==0 or i%7==2 or i==34
    body+=("100000"+"00000000011111"*ch+"0"*11) if reset else "0"
    body+="0"+"1"*ch+"0"
    body+=_unit_samples(i,j,length,ch,reset)
    return body


def lengths(rig):
    # Variable-length lossless blocks can span any integral number of
    # minimum units. The last single unit has no explicit size.
    for shift, rate, n, ch in [
        (1, 8000, 512, 1),
        (2, 8000, 512, 2),
        (3, 22050, 1024, 1),
        (4, 44100, 2048, 2),
    ]:
        stem=f"lossless-units-{shift}"
        units=1<<shift
        frames=[]
        for i in range(35):
            sizes,body=_unit_sizes(i,units,ch,shift)
            body+="101"+format(17,f"0{n.bit_length()}b") if i==17 else "0"
            for j in range(len(sizes)):
                body+=_unit_block(i,j,sizes,(n,shift,ch))
            frames.append(body+"00")
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=8
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,ch,rate,stride*rate//n,stride,16,18,16,
                 4 if ch==1 else 3,0,0,64+8*shift)
        _write_frames(rig,stem,fmt,frames,stride)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==(35*n-17)*ch and len(actual)==70*n-34
        assert all(x==ref[j//2*ch+j%ch] for j,x in enumerate(actual)),stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        print(stem,"variable blocks and seeks OK")


def _boundary_frame(i,shift):
    if shift==1:
        layout,sizes=[("01010",[512,256,256]),("00101",[512,256,256]),
                      ("01001",[256,512,256]),("00110",[256,512,256])][i%4]
    else:
        # Left and right meet at sample 256 for a shared tail.
        layout,sizes=[("0100100001101",[256,128,128,256]),
                      ("0010100001101",[128,256,128,256])][i%2]
    body=layout+"0"
    for j,length in enumerate(sizes):
        if i%3==0 or i==34:
            # Use extra reset and padding fields to end on a packet boundary.
            reset=j==0 or (i==34 and shift==2 and j==1)
            body+=("100000"+"00000000011111"*2+"0"*11) if reset else "0"
            body+="1100000" if i==34 and shift==1 and j==0 else "10"
            for c in range(2):
                body+=format(1+i*100+10*j+c,"016b")*length
        else:
            body+="100000"+"00000000011111"*2+"0"*11+"0110"
            for c in range(2):
                body+="0"*17+format(100+i*10+j+c,"016b")
                body += "".join(
                    ("10", "110", "0")[(i + j + c + k) % 3]
                    for k in range(length - 1)
                )
    return body+"00"


def boundaries(rig):
    _independent_boundaries(rig)
    _surround_boundaries(rig)


def _independent_boundaries(rig):
    # Explicit channel masks with unequal boundaries. Even a block
    # assigned to one channel carries both encoded planes.
    for shift in (1,2):
        frames=[_boundary_frame(i,shift) for i in range(35)]
        stride=(len(frames[-1])+(38 if shift==1 else 36))//8
        width=(stride*8).bit_length()
        fmt=pack("<HHIIHHHHIIII",0x163,2,8000,stride*8000//512,stride,16,18,16,3,0,0,64+8*shift)
        data=bytearray()
        for i,body in enumerate(frames):
            packet = (
                f"{i % 16:04b}00"
                + "0" * width
                + format(width + len(body), f"0{width}b")
                + body
            )
            assert len(packet)<=stride*8 and (i!=34 or len(packet)==stride*8)
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        stem=f"lossless-independent-{shift}"
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=rig.ff("-i",stem+".wav","-f","f32le","-")
        actual=rig.example("pcm",stem+".wav")
        assert len(ref) == 35 * 512 * 8 and actual == ref, (
            stem,
            len(ref),
            next(
                (i // 8 for i, (a, b) in enumerate(zip(actual, ref)) if a != b),
                None,
            ),
        )
        assert actual==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        print(stem,"independent channel blocks and seeks OK")


def _surround_boundaries(rig):
    # All but the right channel share a long block. The right channel
    # takes two half blocks. Fill the last packet with short Rice codes.
    for ch,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        frames=[]
        for i in range(20):
            body="01"+"0"+"1"*(ch-2)+"100"
            for j,length in enumerate((512,256,256)):
                body+="100000"+"00000000011111"*ch+"0"*11+"0"+"1"*ch+"0"
                for c in range(ch):
                    body+="0"*17+format(100+i*10+j+c,"016b")
                    if i==19:
                        body+="110"*(length-11)+"0"*10
                    else:
                        body += "".join(
                            ("10", "110", "0")[(i + j + c + k) % 3]
                            for k in range(length - 1)
                        )
            frames.append(body+"00")
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=8
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,ch,8000,stride*8000//512,stride,16,18,16,mask,0,0,72)
        data=bytearray()
        for i,body in enumerate(frames):
            packet = (
                f"{i % 16:04b}00"
                + "0" * width
                + format(width + len(body), f"0{width}b")
                + body
            )
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        stem=f"lossless-groups-{ch}"
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==20*512*ch and len(actual)==20*512*2
        order=[j for j in range(11) if mask>>j&1]
        for j in range(20*512):
            values=dict(zip(order,ref[j*ch:(j+1)*ch]))
            for side,other in enumerate(((2,4,8,9),(2,5,8,10))):
                value = values[side] + sum(
                    values.get(k, 0) for k in other
                ) / math.sqrt(2)
                assert abs(actual[2*j+side]-value)<1e-7,(ch,j,side)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        print(stem,"unequal surround channel groups OK")


def predictor(rig):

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
            body="001"+"0"*5+"00000000011111"+f"{decay:03b}"+"00000000"+"0100"+"0"*32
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
    fmt=pack("<HHIIHHHHIIII",0x163,1,8000,stride*8000//512,stride,16,18,16,4,0,0,64)
    data=bytearray()
    for i,body in enumerate(frames):
        packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
        assert len(packet)<=stride*8,(i,len(packet),stride*8)
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/"chain.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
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
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/"trim.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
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
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/"drop.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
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
        _write_frames(rig,stem,fmt,frames,stride)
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
    print("WMA Lossless cross-channel prediction for three through eight speakers OK")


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
        fmt=pack("<HHIIHHHHIIII",0x163,1,8000,stride*8000//512,stride,24,18,24,4,0,0,64)
        data=bytearray()
        for i,body in enumerate(frames):
            packet = (
                f"{i % 16:04b}00"
                + "0" * width
                + format(width + len(body), f"0{width}b")
                + body
            )
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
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
            fmt=pack("<HHIIHHHHIIII",0x163,1,8000,stride*8000//512,stride,depth,18,depth,4,0,0,64)
            data=bytearray()
            for i,body in enumerate(frames):
                packet=f"{i%16:04b}00"+"0"*10+f"{len(body)+10:010b}"+body
                assert len(packet)<=stride*8
                data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
            wave = (
                b"WAVEfmt "
                + pack("<I", len(fmt))
                + fmt
                + b"data"
                + pack("<I", len(data))
                + data
            )
            (rig.root / (stem + ".wav")).write_bytes(
                b"RIFF" + pack("<I", len(wave)) + wave
            )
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
        fmt=pack("<HHIIHHHHIIII",0x163,2,8000,stride*8000//n,stride,depth,18,depth,3,0,0,flags)
        _write_frames(rig,stem,fmt,frames,stride)
        rig.ff("-i",f"{stem}.wav","-c","copy","-packet_size","1024",f"{stem}.wma")
        ref=rig.ff("-i",f"{stem}.wav","-f","f32le","-")
        assert len(ref)==len(frames)*n*2*4
        assert (
            ref
            == rig.example("pcm", f"{stem}.wav")
            == rig.example("pcm", f"{stem}.wma")
        )
        rig.example("seek",f"{stem}.wav",f"{stem}.wma")
        print(f"WMA Lossless {depth}-bit stereo cascades, {n} samples, joint={joint}, {mode} OK")
