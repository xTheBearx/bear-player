"""WMA Lossless unit lengths, frame boundaries and channel groups."""

import array
import math
from struct import pack
from .wma_wave import wave_bytes, write_frames


def _unit_samples(position, length, ch, reset):
    i, j = position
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
    body+=_unit_samples((i, j), length, ch, reset)
    return body


def _unit_frames(n, shift, ch):
    units=1<<shift
    frames=[]
    for i in range(35):
        sizes,body=_unit_sizes(i,units,ch,shift)
        body+="101"+format(17,f"0{n.bit_length()}b") if i==17 else "0"
        for j in range(len(sizes)):
            body+=_unit_block(i,j,sizes,(n,shift,ch))
        frames.append(body+"00")
    return frames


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
        frames = _unit_frames(n, shift, ch)
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=8
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,ch,rate,stride*rate//n,stride,16,18,16,
                 4 if ch==1 else 3,0,0,64+8*shift)
        write_frames(rig, stem, fmt, frames)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==(35*n-17)*ch and len(actual)==70*n-34
        assert all(x==ref[j//2*ch+j%ch] for j,x in enumerate(actual)),stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        print(stem,"variable blocks and seeks OK")


def _reset_block(i, j, shift, length):
    body = ""
    # Use extra reset and padding fields to end on a packet boundary.
    reset=j==0 or (i==34 and shift==2 and j==1)
    body+=("100000"+"00000000011111"*2+"0"*11) if reset else "0"
    body+="1100000" if i==34 and shift==1 and j==0 else "10"
    for c in range(2):
        body+=format(1+i*100+10*j+c,"016b")*length
    return body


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
            body += _reset_block(i, j, shift, length)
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


def _independent_packets(frames, width, stride):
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
    return data


def _independent_boundaries(rig):
    # Explicit channel masks with unequal boundaries. Even a block
    # assigned to one channel carries both encoded planes.
    for shift in (1,2):
        frames=[_boundary_frame(i,shift) for i in range(35)]
        stride=(len(frames[-1])+(38 if shift==1 else 36))//8
        width=(stride*8).bit_length()
        fmt = pack(
            "<HHIIHHHHIIII", 0x163, 2, 8000, stride*8000//512, stride, 16,
            18, 16, 3, 0, 0, 64+8*shift,
        )
        data = _independent_packets(frames, width, stride)
        stem=f"lossless-independent-{shift}"
        wave = wave_bytes(fmt, data)
        (rig.root/f"{stem}.wav").write_bytes(wave)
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


def _surround_samples(i, j, length, ch):
    body = ""
    for c in range(ch):
        body+="0"*17+format(100+i*10+j+c,"016b")
        if i==19:
            body+="110"*(length-11)+"0"*10
        else:
            body += "".join(
                ("10", "110", "0")[(i + j + c + k) % 3]
                for k in range(length - 1)
            )
    return body


def _surround_frames(ch):
    frames=[]
    for i in range(20):
        body="01"+"0"+"1"*(ch-2)+"100"
        for j,length in enumerate((512,256,256)):
            body+="100000"+"00000000011111"*ch+"0"*11+"0"+"1"*ch+"0"
            body += _surround_samples(i, j, length, ch)
        frames.append(body+"00")
    return frames


def _surround_packets(frames, stride, width):
    data=bytearray()
    for i,body in enumerate(frames):
        packet = (
            f"{i % 16:04b}00"
            + "0" * width
            + format(width + len(body), f"0{width}b")
            + body
        )
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    return data


def _check_surround(ch, mask, ref, actual):
    order=[j for j in range(11) if mask>>j&1]
    for j in range(20*512):
        values=dict(zip(order,ref[j*ch:(j+1)*ch]))
        for side,other in enumerate(((2,4,8,9),(2,5,8,10))):
            value = values[side] + sum(
                values.get(k, 0) for k in other
            ) / math.sqrt(2)
            assert abs(actual[2*j+side]-value)<1e-7,(ch,j,side)


def _surround_boundaries(rig):
    # All but the right channel share a long block. The right channel
    # takes two half blocks. Fill the last packet with short Rice codes.
    for ch,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        frames = _surround_frames(ch)
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=8
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt = pack(
            "<HHIIHHHHIIII", 0x163, ch, 8000, stride*8000//512, stride, 16,
            18, 16, mask, 0, 0, 72,
        )
        data = _surround_packets(frames, stride, width)
        stem=f"lossless-groups-{ch}"
        wave = wave_bytes(fmt, data)
        (rig.root/f"{stem}.wav").write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==20*512*ch and len(actual)==20*512*2
        _check_surround(ch, mask, ref, actual)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        print(stem,"unequal surround channel groups OK")
