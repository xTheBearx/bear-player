"""WMA Professional frame boundaries, scale factors and gain."""

import array
import subprocess as sp
from struct import pack

from .wma_wave import WmaFormat, mux_wma, padded_frames, wave_bytes


def _vector_payload(stride):
    payload=bytearray()
    for i in range(42):
        groups=[]
        for j in range(9):
            signs=f"{(i+j)%16:04b}"
            groups.append("100000"+signs)
            groups.append("0"+"1110"+"00010"+signs)
            groups.append("0"+"001"+"1001"+"000011"+"011011"+signs[:3])
        if i%2:
            # A run can reach nine zeros partway through a group.
            groups+=["1000001010","11001","11001","1001110"]
            mode="0"
        else:
            groups+=["11001"]*4
            width=(i//2%3+1)*8
            extension="1"*(width//8-1)+"0"+f"{i+1:0{width}b}"
            groups+=["0"+"1110"+"001"+"1001"+"10110"+extension+"0110"]
            mode="1"+f"{len(groups):010b}"
        book=i//2%2
        body="0001"+mode+"11101001"+("1010011"*6+"11")+str(book)
        body+="".join(groups)+"000"+("0101011","1111111")[book]+"00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        payload+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
    return payload


def _adaptive_vectors(rig):
    # Position the ninth zero (at 2048 samples) in each possible lane.
    # The adaptive threshold changes with the transform length.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),(32000,2048,25),
                         (96000,4096,28),(192000,8192,28)]:
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,128,16,18,16,4,0,0,64)
        payload=bytearray()
        for i in range(12):
            lane=i%4
            pulse=["100110","101111","110001","100111"][lane]+str(i%2)
            threshold=n//256+1
            zeros=0 if lane>=threshold else max(0,(threshold-(3-lane)+3)//4)
            body=(
                "00010"+"00000000"+"1"*bands+"0"
                +pulse+"11001"*zeros+"000010101100"
            )
            packet=f"{i:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
            payload+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
        stem=f"pro-adaptive-{rate}.wav"
        wave = wave_bytes(fmt, payload)
        (rig.root/stem).write_bytes(wave)
        actual=array.array("f",rig.example("pcm",stem))
        ref=array.array("f",rig.ff("-i",stem,"-f","f32le","-"))
        assert len(actual)==2*len(ref)==22*n
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000001
        rig.example("seek",stem)


def vectors(rig):
    # Vector groups include four magnitudes, two independent pairs or
    # single values with extensions. Signs follow all four magnitudes.
    for rate in (44100,48000):
        stride=256
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,stride,16,18,16,4,0,0,64)
        payload = _vector_payload(stride)
        stem=f"pro-vectors-{rate}"
        wave = wave_bytes(fmt, payload)
        mux_wma(rig, stem, wave)
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        reference=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==2*len(reference)==41*4096 and max(reference)>0.01
        assert max(abs(a-b) for a,b in zip(actual[::2],reference))<0.00002
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print(
        "WMA Professional vector groups and "
        "adaptive run/level transitions OK"
    )
    _adaptive_vectors(rig)


def _overlap_body(i):
    if i % 7 == 0:
        body = "000000"
    else:
        book = i % 2
        scales = "".join(
            ("1", "01", "001", "00000", "00010")[(j + i) % 5] for j in range(26)
        )
        body = (
            "00011"
            + "0" * 10
            + f"{(i - 18) % 64:06b}{i % 4:02b}"
            + scales
            + str(book)
        )
        codes = [
            ("00", "011", "110", "1110", "101001"),
            ("00", "010", "011", "1000", "1010"),
        ][book]
        body += "".join(
            codes[(j + i) % 5] + str((j + i) % 2) for j in range(35)
        )
        body += ("0101011", "1111111")[book] + "00"
    return body


def overlap(rig):
    # One long mono WMA Professional frame per packet. Exercise the
    # two run/level tables, varying scale steps, silence and overlap.
    for rate,stride in ((44100,128),(48000,256)):
        stem=f"pro-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,stride,16,18,16,4,0,0,64)
        width=(8*stride).bit_length()
        data=bytearray()
        for i in range(39):
            body = _overlap_body(i)
            packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave = wave_bytes(fmt, data)
        mux_wma(rig, stem, wave)
        reference=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(reference)==38*4096 and max(reference)>0.001
        assert max(abs(a-b) for a,b in zip(actual[::2],reference))<0.00002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional long mono frames, PCM and seeks OK")


def _continuation_wave(stride):
    width=(8*stride).bit_length()
    capacity=8*stride-6-width
    data=bytearray()
    for i in range(21):
        body="0"*8+"00011"+"0"*10+f"{i%12:06b}00"+"1"*26+"0"
        body+=("00"+str(i%2))*(320 if i==20 else 80)+"010101110"
        length=len(body)+width
        prefix=min(length,8*stride)
        bits=f"{prefix:0{width}b}"+body
        packet=f"{i%16:04b}10"+"0"*width+bits[:capacity]
        data+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        bits=bits[capacity:]
        while bits:
            count=capacity if len(bits)>capacity else 8*stride
            part=(
                f"{len(data)//stride%16:04b}10{count:0{width}b}"
                +bits[:capacity]
            )
            data+=int(part.ljust(8*stride,"1"),2).to_bytes(stride,"big")
            bits=bits[capacity:]
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,0xc0)
    wave = wave_bytes(fmt, data)
    return wave


def _reject_bad_tail(rig):
    # Keep a valid RIFF container while shortening the last frame or
    # making a whole additional packet appear to be final padding.
    wave=(rig.root/"drc-44.wav").read_bytes()
    cut=wave.index(b"data")+8
    packets=wave[cut:]
    # Replace the final carry marker by a full continuation while
    # preserving its audio, then append a new empty final packet.
    last=int.from_bytes(packets[-44:],"big") & ((1<<337)-1)
    full=((int("011110",2)<<346) | (337<<337) | last).to_bytes(44,"big")
    extra=((int("100010",2)<<346) | (352<<337)).to_bytes(44,"big")
    for name,bad in [("missing",packets[:-44]),
                     ("excess",packets[:-44]+full+extra)]:
        path=rig.root/f"drc-{name}.wav"
        path.write_bytes(
            wave[:4]+pack("<I",cut+len(bad)-8)
            +wave[8:cut-4]+pack("<I",len(bad))+bad
        )
        exe=rig.binary("pcm")
        run=sp.run([exe,path],capture_output=True,timeout=10)
        assert run.returncode and not run.stdout and (
            b"Unsupported or invalid file" in run.stderr),name


def continuations(rig):
    # Windows encoders mark sync packets, add a DRC byte and can set
    # the padding bit. The final frame occupies one to four packets.
    # In the split cases both length fields saturate at the packet size.
    for stride in (44,60,128,256):
        wave = _continuation_wave(stride)
        (rig.root/f"drc-{stride}.wav").write_bytes(wave)
    raw=rig.example("pcm","drc-256.wav")
    assert len(raw)==20*2048*8
    for stride in (44,60,128):
        stem=f"drc-{stride}"
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        assert (
            raw==rig.example("pcm",stem+".wav")
            ==rig.example("pcm",stem+".wma")
        )
        if stride<128:
            rig.check_modes(stem+".wma","pro-long-span")
        rig.example("seek",stem+".wav",stem+".wma")
    _reject_bad_tail(rig)
    print("WMA Professional sync flags, DRC and saturated frame lengths OK")
    _spanning_frames(rig)


def _write_spanning(rig, stride):
    width=(stride*8).bit_length()
    capacity=stride*8-6-width
    data=bytearray()
    tail=""
    i=0
    while i<60 or tail:
        carry=min(len(tail),capacity)
        while i<60 and len(tail)<capacity:
            bins=(57,147,96,135)[i%4]
            body="00011"+"0"*10+f"{i%12:06b}00"+"1"*26+"0"
            body+=("00"+str(i%2))*bins+"01010110"
            length=width+len(body)+1
            assert length<1<<width
            more=i<59 and len(tail)+length<capacity
            tail+=f"{length:0{width}b}"+body+str(int(more))
            i+=1
        packet=(
            f"{len(data)//stride%16:04b}00{carry:0{width}b}"
            +tail[:capacity]
        )
        tail=tail[capacity:]
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,64)
    wave = wave_bytes(fmt, data)
    (rig.root/f"span-{stride}.wav").write_bytes(wave)


def _spanning_frames(rig):
    # A two-bit prefix fragment followed by two full continuation
    # packets and a partial one. Repacketize the same frames at a
    # larger stride for an independent PCM comparison.
    _write_spanning(rig, 128)
    _write_spanning(rig, 32)
    ref=array.array("f",rig.ff("-i","span-128.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","span-32.wav"))
    assert len(actual)==2*len(ref)==59*4096 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002
    rig.ff("-i","span-32.wav","-c","copy","-packet_size","512","span-32.wma")
    assert (
        actual.tobytes()==rig.example("pcm","span-32.wma")
        ==rig.example("pcm","span-128.wav")
    )
    rig.example("seek","span-32.wav","span-32.wma")
    rig.check_modes("span-32.wma", "pro-long-span")
    rig.check_modes("span-128.wav")
    print("WMA Professional frames across three and four packets OK")


def _packed_frames(coded, packet, count, stride):
    capacity = stride * 8 - 6 - (stride * 8).bit_length()
    output = bytearray()
    i = 0
    tail = ""
    while i < count or tail:
        body = tail
        carry = len(tail)
        tail = ""
        while i < count and len(body) < capacity:
            size = len(coded(i, False))
            body += coded(i, i + 1 < count and len(body) + size < capacity)
            i += 1
        tail = body[capacity:]
        output += packet(len(output) // stride, carry, body[:capacity])
    return output


def _check_packed_pcm(rig, name, expected):
    rig.ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
    assert (
        expected==rig.example("pcm",name+".wav")
        ==rig.example("pcm",name+".wma")
    )
    ref=array.array("f",rig.ff("-i",name+".wav","-f","f32le","-"))
    actual=array.array("f",expected)
    assert len(actual)==2*len(ref)
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.00002
    rig.example("seek",name+".wav",name+".wma")


def _write_packed(rig, stride):
    width=(stride*8).bit_length()
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,64)
    def coded(i,more):
        body="00011"+"0"*10+f"{(i%27):06b}00"+"1"*26+"0"
        body+=("001" if i%2 else "000")*20+"01010110"+str(int(more))
        return f"{len(body)+width:0{width}b}"+body
    def packet(i,carry,body):
        bits=f"{i%16:04b}00{carry:0{width}b}"+body
        return int(bits.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    def write(name,payload):
        wave = wave_bytes(fmt, payload)
        (rig.root/name).write_bytes(wave)
    count=148
    write(
        "plain.wav",
        b"".join(packet(i,0,coded(i,False)) for i in range(count))
    )
    expected=rig.example("pcm","plain.wav")
    output = _packed_frames(coded, packet, count, stride)
    name=f"pro-packed-{stride}"
    write(name+".wav",output)
    return name, expected


def _check_packed(rig):
    # Repack the same coded frames without changing any samples. Full
    # packets split a frame, including splits inside its length prefix.
    for stride in (128,130,174):
        name, expected = _write_packed(rig, stride)
        _check_packed_pcm(rig, name, expected)
    print("Packed and split WMA Professional frames OK")


def padding(rig):
    # End each frame on a fresh packet boundary with zero fill. At a
    # 32-byte stride, these leave 216, 9, 6, 3 and 0 spare bits.
    bodies=[]
    for i in range(150):
        bins=(66,135,136,137,138)[i%5]
        body="00011"+"0"*10+f"{i%12:06b}00"+"1"*26+"0"
        bodies.append(body+("00"+str(i%2))*bins+"010101100")
    padded = padded_frames(rig, "padded", WmaFormat(1, 32), bodies)
    assert padded == padded_frames(rig, "aligned", WmaFormat(1, 128), bodies)
    ref=array.array("f",rig.ff("-i","padded.wav","-f","f32le","-"))
    assert len(ref)==149*2048 and max(map(abs,ref))>0.001
    assert max(
        abs(a-b)
        for a,b in zip(array.array("f",padded)[::2],ref)
    )<0.000002
    print("WMA Professional padded continuations and exact packet endings OK")
    _check_packed(rig)


def _gain_payload():
    data=bytearray()
    levels=[-95,-65,-63,-62,-33,-32,-31,0,30,31,32,45,61,62,63,0]
    for i,q in enumerate(levels*3):
        base=min(31,max(-32,q))
        gain=f"{base%64:06b}"
        if base in (-32,31):
            repeats,last=divmod(abs(q-base),31)
            gain+="11111"*repeats+f"{last:05b}"
        # One signed coefficient, uniform scale across all bands.
        body="00011"+"0"*10+gain+"00"+"1"*26+"000"+str(i%2)+"010101100"
        packet=f"{i%16:04b}"+"0"*13+f"{len(body)+11:011b}"+body
        data+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
    return data


def _check_gain_blocks(stem, ref, actual):
    for j in range(0, len(ref), 2048):
        block = ref[j : j + 2048]
        error = max(
            abs(a - b) for a, b in zip(actual[2 * j : 2 * j + 4096 : 2], block)
        )
        assert error < 0.00001 * max(map(abs, block)), (
            stem,
            j,
            error,
            max(map(abs, block)),
        )


def gain(rig):
    # Explicit gain extensions on both sides of the signed range.
    # Valid bits in the extended header may differ from the WAV field.
    for rate in (44100,48000):
        for nominal,depth in [(8,8),(16,16),(16,20),(24,24),(16,24),(32,32)]:
            stem=f"pro-gain-{rate}-{nominal}-{depth}"
            fmt = pack(
                "<HHIIHHHHIIII", 0x162, 1, rate, 16000, 128, nominal,
                18, depth, 4, 0, 0, 64,
            )
            data = _gain_payload()
            wave = wave_bytes(fmt, data)
            mux_wma(rig, stem, wave)
            ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",rig.example("pcm",stem+".wav"))
            assert len(actual)==2*len(ref)==47*4096 and max(map(abs,ref))>0.1
            _check_gain_blocks(stem, ref, actual)
            assert actual.tobytes()==rig.example("pcm",stem+".wma")
            rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional sample precision and extended gains OK")
    _frequency_grid(rig)


def _base_rates():
    configurations=[
        (8000,512,18,18,17),(11025,512,20,20,17),(12000,512,20,20,17),
        (16000,512,22,21,17),(22050,1024,23,23,20),(24000,2048,23,23,23),
        (32000,2048,25,25,24),(44100,2048,26,26,23),(48000,2048,26,26,23),
        (64000,4096,27,27,26),(88200,4096,28,28,25),(96000,4096,28,28,25),
        (176400,8192,28,28,25),(192000,8192,28,28,25)]
    cases=[]
    for rate,base,normal,half,quarter in configurations:
        cases.extend([
            (rate,base,normal,64),
            (rate,base//2,half,68),(rate,base//4,quarter,70)
        ])
        if base<8192:
            cases.append((rate,base*2,normal,66))
    return cases


def _edge_rates(cases):
    # For each of 20675, 28575 and 41375 Hz these rates put a rounding
    # threshold less than a hertz below and above the band boundary.
    cases.extend(
        (rate,4096,28,64)
        for rate in (89046,88492,92231,93412,90384,95694)
    )
    # Nonstandard rates and both sides of the frame-length cutoffs.
    cases.extend([
        (9000,512,19,64),(15999,512,22,64),
        (16001,1024,22,64),(18900,1024,22,64),
        (22049,1024,23,64),(22051,2048,23,64),
        (23000,2048,23,64),(37800,2048,25,64),
        (47999,2048,26,64),(48001,4096,26,64),
        (50000,4096,26,64),(64001,4096,27,64),
        (80000,4096,27,64),(96001,8192,28,64),
        (128000,8192,28,64),(176399,8192,28,64)])


def _extensible_format(fmt, data):
    ext=b"\xfe\xff"+fmt[2:16]+pack("<HHII",40,16,4,0x162)
    ext+=bytes.fromhex("00001000800000aa00389b71")+fmt[18:]
    wave = wave_bytes(ext, data)
    return wave


def _grid_data(stride, n, bands):
    width=(8*stride).bit_length()
    data=bytearray()
    for i in range(19):
        scales="".join(("01","001")[(i+j)%2] for j in range(bands))
        body="00011"+"0"*(n.bit_length()-2)+"00000011"+scales+"0"
        body+=("000001" if i%2 else "001000")*(n//2-1)+"000010101100"
        packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    return data


def _frequency_grid(rig):
    # Cover the entire frequency grid with stepped scales and signed
    # unit coefficients. The frame length controls both overlap and seek.
    # Band counts for default, double, half and quarter frame options.
    cases = _base_rates()
    _edge_rates(cases)
    for rate,n,bands,flags in cases:
        stem=f"pro-spectrum-{rate}-{flags}"
        stride=n//2
        fmt = pack(
            "<HHIIHHHHIIII", 0x162, 1, rate, rate//2, stride, 16,
            18, 16, 4, 0, 0, flags,
        )
        data = _grid_data(stride, n, bands)
        wave = wave_bytes(fmt, data)
        mux_wma(rig, stem, wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==36*n and max(map(abs,ref))>0.1,stem
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        wave = _extensible_format(fmt, data)
        (rig.root/(stem+"-ext.wav")).write_bytes(wave)
        assert actual.tobytes()==rig.example("pcm",stem+"-ext.wav")
        rig.example("seek",stem+".wav",stem+".wma",stem+"-ext.wav")
    print(f"WMA Professional full spectrum and seeks at "
          f"{len(cases)} frame size/rate combinations OK")
