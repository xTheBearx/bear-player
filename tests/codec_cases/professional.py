"""WMA Professional frame boundaries, scale factors and channel coupling."""
import array
import math
import subprocess as sp
from pathlib import Path
from struct import pack


def padded_frames(rig, stem,channels,stride,bodies,tag=0x162,rate=44100):
    width=(stride*8).bit_length()
    capacity=stride*8-6-width
    data=bytearray()
    for body in bodies:
        length=width+len(body)
        assert length<1<<width
        frame=f"{length:0{width}b}"+body
        for pos in range(0,length,capacity):
            payload=frame[pos:pos+capacity]
            carry=len(payload) if pos else 0
            packet=f"{len(data)//stride%16:04b}00{carry:0{width}b}"+payload
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    fmt=pack("<HHIIHHHHIIII",tag,channels,rate,16000*channels,stride,16,18,16,
             4 if channels==1 else 3,0,0,64)
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
    raw=rig.example("pcm",stem+".wav")
    assert raw==rig.example("pcm",stem+".wma")
    rig.example("seek",stem+".wav",stem+".wma")
    return raw


def vectors(rig):
    # Vector groups include four magnitudes, two independent pairs or
    # single values with extensions. Signs follow all four magnitudes.
    for rate in (44100,48000):
        stride=256
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,stride,16,18,16,4,0,0,64)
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
        stem=f"pro-vectors-{rate}"
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        reference=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==2*len(reference)==41*4096 and max(reference)>0.01
        assert max(abs(a-b) for a,b in zip(actual[::2],reference))<0.00002
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional vector groups and adaptive run/level transitions OK")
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
            body="00010"+"00000000"+"1"*bands+"0"+pulse+"11001"*zeros+"000010101100"
            packet=f"{i:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
            payload+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
        stem=f"pro-adaptive-{rate}.wav"
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (rig.root/stem).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        actual=array.array("f",rig.example("pcm",stem))
        ref=array.array("f",rig.ff("-i",stem,"-f","f32le","-"))
        assert len(actual)==2*len(ref)==22*n
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000001
        rig.example("seek",stem)


def overlap(rig):
    # One long mono WMA Professional frame per packet. Exercise the
    # two run/level tables, varying scale steps, silence and overlap.
    for rate,stride in ((44100,128),(48000,256)):
        stem=f"pro-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,stride,16,18,16,4,0,0,64)
        width=(8*stride).bit_length()
        data=bytearray()
        for i in range(39):
            if i%7==0:
                body="000000"
            else:
                book=i%2
                scales="".join(("1","01","001","00000","00010")[(j+i)%5] for j in range(26))
                body="00011"+"0"*10+f"{(i-18)%64:06b}{i%4:02b}"+scales+str(book)
                codes=[("00","011","110","1110","101001"),("00","010","011","1000","1010")][book]
                body+="".join(codes[(j+i)%5]+str((j+i)%2) for j in range(35))
                body+=("0101011","1111111")[book]+"00"
            packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        reference=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(reference)==38*4096 and max(reference)>0.001
        assert max(abs(a-b) for a,b in zip(actual[::2],reference))<0.00002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional long mono frames, PCM and seeks OK")


def continuations(rig):
    # Windows encoders mark sync packets, add a DRC byte and can set
    # the padding bit. The final frame occupies one to four packets.
    # In the split cases both length fields saturate at the packet size.
    for stride in (44,60,128,256):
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
                part=f"{len(data)//stride%16:04b}10{count:0{width}b}"+bits[:capacity]
                data+=int(part.ljust(8*stride,"1"),2).to_bytes(stride,"big")
                bits=bits[capacity:]
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,0xc0)
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/f"drc-{stride}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    raw=rig.example("pcm","drc-256.wav")
    assert len(raw)==20*2048*8
    for stride in (44,60,128):
        stem=f"drc-{stride}"
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        assert raw==rig.example("pcm",stem+".wav")==rig.example("pcm",stem+".wma")
        if stride<128:
            rig.check_modes(stem+".wma","pro-long-span")
        rig.example("seek",stem+".wav",stem+".wma")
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
        path.write_bytes(wave[:4]+pack("<I",cut+len(bad)-8)+wave[8:cut-4]+pack("<I",len(bad))+bad)
        exe=rig.binary("pcm")
        run=sp.run([exe,path],capture_output=True,timeout=10)
        assert run.returncode and not run.stdout and (
            b"Unsupported or invalid file" in run.stderr),name
    print("WMA Professional sync flags, DRC and saturated frame lengths OK")
    # A two-bit prefix fragment followed by two full continuation
    # packets and a partial one. Repacketize the same frames at a
    # larger stride for an independent PCM comparison.
    def spanning(stride):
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
            packet=f"{len(data)//stride%16:04b}00{carry:0{width}b}"+tail[:capacity]
            tail=tail[capacity:]
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,64)
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/f"span-{stride}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    spanning(128)
    spanning(32)
    ref=array.array("f",rig.ff("-i","span-128.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","span-32.wav"))
    assert len(actual)==2*len(ref)==59*4096 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002
    rig.ff("-i","span-32.wav","-c","copy","-packet_size","512","span-32.wma")
    assert actual.tobytes()==rig.example("pcm","span-32.wma")==rig.example("pcm","span-128.wav")
    rig.example("seek","span-32.wav","span-32.wma")
    rig.check_modes("span-32.wma", "pro-long-span")
    rig.check_modes("span-128.wav")
    print("WMA Professional frames across three and four packets OK")


def padding(rig):
    # End each frame on a fresh packet boundary with zero fill. At a
    # 32-byte stride, these leave 216, 9, 6, 3 and 0 spare bits.
    bodies=[]
    for i in range(150):
        bins=(66,135,136,137,138)[i%5]
        body="00011"+"0"*10+f"{i%12:06b}00"+"1"*26+"0"
        bodies.append(body+("00"+str(i%2))*bins+"010101100")
    padded=padded_frames(rig, "padded",1,32,bodies)
    assert padded==padded_frames(rig, "aligned",1,128,bodies)
    ref=array.array("f",rig.ff("-i","padded.wav","-f","f32le","-"))
    assert len(ref)==149*2048 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(array.array("f",padded)[::2],ref))<0.000002
    print("WMA Professional padded continuations and exact packet endings OK")
    # Repack the same coded frames without changing any samples. Full
    # packets split a frame, including splits inside its length prefix.
    for stride in (128,130,174):
        width=(stride*8).bit_length()
        capacity=stride*8-6-width
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,64)
        def coded(i,more):
            body="00011"+"0"*10+f"{(i%27):06b}00"+"1"*26+"0"
            body+=("001" if i%2 else "000")*20+"01010110"+str(int(more))
            return f"{len(body)+width:0{width}b}"+body
        def packet(i,carry,body):
            bits=f"{i%16:04b}00{carry:0{width}b}"+body
            return int(bits.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        def write(name,payload):
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
            (rig.root/name).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        count=148
        write("plain.wav",b"".join(packet(i,0,coded(i,False)) for i in range(count)))
        expected=rig.example("pcm","plain.wav")
        output=bytearray()
        i=0
        tail=""
        while i<count or tail:
            body=tail
            carry=len(tail)
            tail=""
            while i<count and len(body)<capacity:
                size=len(coded(i,False))
                body+=coded(i,i+1<count and len(body)+size<capacity)
                i+=1
            tail=body[capacity:]
            output+=packet(len(output)//stride,carry,body[:capacity])
        name=f"pro-packed-{stride}"
        write(name+".wav",output)
        rig.ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        assert expected==rig.example("pcm",name+".wav")==rig.example("pcm",name+".wma")
        ref=array.array("f",rig.ff("-i",name+".wav","-f","f32le","-"))
        actual=array.array("f",expected)
        assert len(actual)==2*len(ref)
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.00002
        rig.example("seek",name+".wav",name+".wma")
    print("Packed and split WMA Professional frames OK")


def gain(rig):
    # Explicit gain extensions on both sides of the signed range.
    # Valid bits in the extended header may differ from the WAV field.
    for rate in (44100,48000):
        for nominal,depth in [(8,8),(16,16),(16,20),(24,24),(16,24),(32,32)]:
            stem=f"pro-gain-{rate}-{nominal}-{depth}"
            fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,128,nominal,18,depth,4,0,0,64)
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
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
            (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
            rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
            ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",rig.example("pcm",stem+".wav"))
            assert len(actual)==2*len(ref)==47*4096 and max(map(abs,ref))>0.1
            for j in range(0,len(ref),2048):
                block=ref[j:j+2048]
                error=max(abs(a-b) for a,b in zip(actual[2*j:2*j+4096:2],block))
                assert error<0.00001*max(map(abs,block)),(stem,j,error,max(map(abs,block)))
            assert actual.tobytes()==rig.example("pcm",stem+".wma")
            rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional sample precision and extended gains OK")
    # Cover the entire frequency grid with stepped scales and signed
    # unit coefficients. The frame length controls both overlap and seek.
    # Band counts for default, double, half and quarter frame options.
    configurations=[
        (8000,512,18,18,17),(11025,512,20,20,17),(12000,512,20,20,17),
        (16000,512,22,21,17),(22050,1024,23,23,20),(24000,2048,23,23,23),
        (32000,2048,25,25,24),(44100,2048,26,26,23),(48000,2048,26,26,23),
        (64000,4096,27,27,26),(88200,4096,28,28,25),(96000,4096,28,28,25),
        (176400,8192,28,28,25),(192000,8192,28,28,25)]
    cases=[]
    for rate,base,normal,half,quarter in configurations:
        cases.extend([(rate,base,normal,64),(rate,base//2,half,68),(rate,base//4,quarter,70)])
        if base<8192:
            cases.append((rate,base*2,normal,66))
    # For each of 20675, 28575 and 41375 Hz these rates put a rounding
    # threshold less than a hertz below and above the band boundary.
    cases.extend((rate,4096,28,64) for rate in (89046,88492,92231,93412,90384,95694))
    # Nonstandard rates and both sides of the frame-length cutoffs.
    cases.extend([
        (9000,512,19,64),(15999,512,22,64),(16001,1024,22,64),(18900,1024,22,64),
        (22049,1024,23,64),(22051,2048,23,64),(23000,2048,23,64),(37800,2048,25,64),
        (47999,2048,26,64),(48001,4096,26,64),(50000,4096,26,64),(64001,4096,27,64),
        (80000,4096,27,64),(96001,8192,28,64),(128000,8192,28,64),(176399,8192,28,64)])
    for rate,n,bands,flags in cases:
        stem=f"pro-spectrum-{rate}-{flags}"
        stride=n//2
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,rate//2,stride,16,18,16,4,0,0,flags)
        width=(8*stride).bit_length()
        data=bytearray()
        for i in range(19):
            scales="".join(("01","001")[(i+j)%2] for j in range(bands))
            body="00011"+"0"*(n.bit_length()-2)+"00000011"+scales+"0"
            body+=("000001" if i%2 else "001000")*(n//2-1)+"000010101100"
            packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==36*n and max(map(abs,ref))>0.1,stem
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        ext=b"\xfe\xff"+fmt[2:16]+pack("<HHII",40,16,4,0x162)
        ext+=bytes.fromhex("00001000800000aa00389b71")+fmt[18:]
        wave=b"WAVEfmt "+pack("<I",len(ext))+ext+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+"-ext.wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        assert actual.tobytes()==rig.example("pcm",stem+"-ext.wav")
        rig.example("seek",stem+".wav",stem+".wma",stem+"-ext.wav")
    print(f"WMA Professional full spectrum and seeks at "
          f"{len(cases)} frame size/rate combinations OK")


def _group_transform(i,channels):
    bands="".join(str((j+i)%2) for j in range(26))
    size=min(channels,6)
    tail=["","","10"][channels-size]
    group="1"*size+"0"*(channels-size)
    angles="".join(f"{(j*11+i)%64:06b}" for j in range(channels*(channels-1)//2))
    signs="".join(str((i+j)%2) for j in range(channels))
    pair="11"+"0"*(channels-2)+("01" if i%2 else "00"+bands)
    pair+=["","","01"][channels-2] if channels<=4 else "1"*(channels-2)+"0"
    transform=["1"*channels+"0",group+"101"+tail,group+"100"+bands+tail,
               pair,pair,"1"*channels+"11"+angles+signs+"1",
               "1"*channels+"11"+angles+signs+"0"+bands][i%7]
    return transform


def groups(rig):
    # Channel-group masks address only unassigned speakers. Compare the
    # stereo fold against a separate mix of the reference decoder's PCM.
    for channels,speakers in [(3,7),(4,51),(5,55),(6,63),(7,1807),(8,1599)]:
        stem=f"pro-group-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,64000,512,16,18,16,speakers,0,0,64)
        payload=bytearray()
        for i in range(21):
            transform=_group_transform(i,channels)
            used="".join(str(int((i+j)%3!=0)) for j in range(channels))
            body="00000"+transform+used+"1"+"0"*(10*channels)
            body+=f"{i:06b}"+"001"+"".join("11" if j%2 else "0" for j in range(channels))
            for j in range(channels):
                body+="00"+"".join(("01","001")[(k+j)%2] for k in range(26))
            for j,active in enumerate(used):
                if active=="1":
                    body+="0"+("00"+str((i+j)%2))*(13+j*3)+"0101011"
            body+="00"
            packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
            payload+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==20*2048*channels and len(actual)==20*4096
        order=[j for j in range(11) if speakers&(1<<j)]
        for side in (0,1):
            sources=[order.index(j) for j in (2,4+side,8,9+side) if j in order]
            for frame in range(20):
                def mixed(t):
                    k=t*channels
                    return ref[k+side]+sum(ref[k+j] for j in sources)/math.sqrt(2)
                error=max(abs(actual[2*t+side]-mixed(t)) for t in range(frame*2048,(frame+1)*2048))
                assert error<0.000002,(stem,side,frame,error)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional multichannel matrices and stereo downmix OK")


def _layout_header(channels,j):
    if not j:
        return "000" if channels==1 else "00000"
    return "00" if channels==1 else "000"


def layouts(rig):
    _shared_layouts(rig)
    _mixed_layouts(rig)


def _shared_packet(i,channels,depth):
    shift=0 if i%5==4 else depth
    n=2048>>shift
    bands=[26,26,23,19,14][shift]
    body="1"+("1"*([0,1,6,14,45][depth]) if shift else ("00" if depth==3 else "0"))
    first=i%2 if shift else 0
    for j in range(1<<shift):
        body+=_layout_header(channels,j)
        if channels==2:
            body+="10" if i%2 else "01"
        if j<first:
            body+="0"*channels
            continue
        body+="1"*channels+"1"+"0"*((n.bit_length()-2)*channels)
        body+=f"{(i+j)%12:06b}"+("00000" if channels==2 else "")
        for ch in range(channels):
            if j:
                body+=str(int(j==first))
            if j==first:
                body+="00"+"".join(("001","01")[(k+ch)%2] for k in range(bands))
        for ch in range(channels):
            body+="0"+("00"+str((i+j+ch)%2))*(11+ch)+"0101011"
    body+="00"
    packet=f"{i%16:04b}00"+"0"*14+f"{len(body)+14:014b}"+body
    return int(packet.ljust(8192,"0"),2).to_bytes(1024,"big")


def _shared_layouts(rig):
    # Shared subframe layouts. Alternate short and full frames across
    # buffer refills, including scale reuse and delayed first activity.
    for channels in (1,2):
        for depth in (1,2,3,4):
            stem=f"pro-short-{channels}-{depth}"
            fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,1024,16,18,16,
                     4 if channels==1 else 3,0,0,64+8*depth)
            payload=bytearray()
            for i in range(37):
                payload+=_shared_packet(i,channels,depth)
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
            (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
            rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
            ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",rig.example("pcm",stem+".wav"))
            assert len(actual)==36*4096 and len(ref)==36*2048*channels
            error=max(abs(a-ref[k//2*channels+k%channels]) for k,a in enumerate(actual))
            assert error<0.000002,(stem,error)
            assert actual.tobytes()==rig.example("pcm",stem+".wma")
            rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional shared subframes and transitions OK")


def _mixed_layouts(rig):
    # Mix unequal subframes in one frame. Each of the three possible
    # half-window positions meets both long and short neighbors.
    for channels in (1,2,6):
        stem=f"pro-mixed-windows-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,512,16,18,16,
                 {1:4,2:3,6:63}[channels],0,0,80)
        payload=bytearray()
        for i in range(38):
            layout=[(1,2,2),(2,1,2),(2,2,1),(0,)][i%4]
            body="1"+"".join(["0","10","11"][k] for k in
                             (layout[:-1] if layout[-1]==2 else layout))
            for j,shift in enumerate(layout):
                body+=_layout_header(channels,j)
                body+={1:"",2:"10",6:"1111110"}[channels]
                if j!=(i//4)%len(layout):
                    body+="0"*channels
                    continue
                body+="1"+"0"*(channels-1)+"1"+"0"*((10-shift)*channels)
                body+="000011"+("" if channels==1 else "000"+"0"*channels)
                body+=(("1" if j else "")+"00"+"1"*[26,26,23][shift])*channels
                body+="0"+("00"+str(i%2))*23+"0101011"
            body+="00"
            packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
            payload+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==37*4096 and len(ref)==37*2048*channels
        assert max(abs(a-b) for a,b in zip(actual[::2],ref[::channels]))<0.000002
        rig.example("seek",stem+".wav")
    print("WMA Professional mixed subframe sizes OK")


def envelope(rig):
    # Reuse a stepped envelope across both directions of a size change.
    # Encode enough consecutive coefficients to expose boundary rounding.
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,32000,1024,16,18,16,4,0,0,80)
    payload=bytearray()
    for i in range(35):
        layout=[(1,2,2),(2,1,2),(2,2,1)][i%3]
        body=["11011","11110","1111110"][i%3]
        for j,shift in enumerate(layout):
            body+=("00" if j else "000")+"11"+"0"*(10-shift)+"000000"
            if j:
                # Update two bands, then reuse the new grid in the next block.
                body+="111011101" if i>=18 and j==1 else "0"
            else:
                body+="00"+("001" if i%2 else "01")*(26 if shift==1 else 23)
            body+="0"+("00"+str((j+i)%2))*((2048>>shift)-1)+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*14+f"{len(body)+14:014b}"+body
        payload+=int(packet.ljust(8192,"0"),2).to_bytes(1024,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
    (rig.root/"pro-remap.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",rig.ff("-i","pro-remap.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","pro-remap.wav"))
    assert len(actual)==2*len(ref)==34*4096
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002
    rig.example("seek","pro-remap.wav")
    print("WMA Professional cross-size scale reuse OK")
    # Escape run widths follow the current transform, even with the
    # same frame length and when the first transform is silent.
    for shift in (1,2,3,4):
        n=2048>>shift
        stem=f"pro-short-escape-{n}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,256,16,18,16,4,0,0,64+shift*8)
        payload=bytearray()
        for i in range(24):
            body="1"*[0,2,7,15,46][shift]
            for j in range(1<<shift):
                body+="00" if j else "000"
                if j!=i%(1<<shift):
                    body+="0"
                    continue
                book=i%2
                body+="11"+"0"*(n.bit_length()-2)+"100001"
                body+=("1" if j else "")+"00"+"1"*[0,26,23,19,14][shift]+str(book)
                esc=["01001010","111100010"][book]
                for k,run in enumerate(("0","1011","110"+format(n//2,f"0{n.bit_length()-1}b"))):
                    value=[132,320,686][k]+i
                    body+=esc+"1"*k+"0"+format(value,f"0{8*(k+1)}b")+run+str((i+k)%2)
                body+=["0101011","1111111"][book]
            body+="00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            payload+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==23*4096 and max(map(abs,ref))>0.001
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        rig.example("seek",stem+".wav")
    print("WMA Professional short subframe coefficient escapes OK")


def masks(rig):
    _independent_masks(rig)
    _independent_center(rig)
    _joined_masks(rig)


def _independent_masks(rig):
    # Assign the long window to either channel in either mask order.
    # The other channel has two short windows and its own scale history.
    stem="pro-independent"
    fmt=pack("<HHIIHHHHIIII",0x162,2,44100,32000,256,16,18,16,3,0,0,72)
    data=bytearray()
    for i in range(39):
        body=("01010","00110","01001","00101")[i%4]+"00"
        lengths=(1024,2048,1024) if i%4 in (0,3) else (2048,1024,1024)
        for j,n in enumerate(lengths):
            body+="000"
            if (i+j)%7==0:
                body+="0"
                continue
            body+="11"+"0"*(n.bit_length()-2)+f"{(i+j)%12:06b}"
            body+=("0" if (i+lengths.index(1024))%7 else "100"+"1"*26) if j==2 else "00"+"1"*26
            body+="0"+("00"+str((i+j)%2))*(7+j*11)+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert len(actual)==len(ref)==38*4096 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(actual,ref))<0.000002,stem
    assert actual.tobytes()==rig.example("pcm",stem+".wma")
    rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional independent channel windows OK")


def _independent_center(rig):
    # The front pair stays coupled while center uses shorter windows.
    stem="pro-independent-center"
    fmt=pack("<HHIIHHHHIIII",0x162,3,44100,32000,256,16,18,16,7,0,0,72)
    data=bytearray()
    for i in range(36):
        body=("011001" if i%2 else "00011110")+"00"
        body+="00001101"+"0"*20+"00000000000"+("00"+"1"*26)*2
        body+="0"+"000"*12+"0101011"
        for j in range(2):
            body+="00011"+"0"*9+"000000"+("0" if j else "00"+"1"*26)
            body+="0"+("00"+str((i+j)%2))*17+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert len(actual)==35*4096 and len(ref)==35*6144
    assert max(abs(a-ref[k//2*3+k%2]-ref[k//2*3+2]/2**0.5) for k,a in enumerate(actual))<0.000002
    rig.example("seek",stem+".wav")
    print("WMA Professional coupled pair with independent center OK")


def _joined_masks(rig):
    # Two quarter windows on the right rejoin a left half-window.
    # From the midpoint onward both channels use the same block.
    stem="pro-join"
    fmt=pack("<HHIIHHHHIIII",0x162,2,44100,32000,256,16,18,16,3,0,0,80)
    data=bytearray()
    for i in range(34):
        body=("0101011111110" if i%2 else "0101011111111")+"00"
        for j,n in enumerate((1024,512,512)):
            body+="00011"+"0"*(n.bit_length()-2)+"000000"
            body+="0" if j==2 else "00"+"1"*(26 if j==0 else 23)
            body+="0"+"000"*13+"0101011"
        for j in range(1 if i%2 else 2):
            body+="00001101"+"0"*(18 if i%2 else 16)+"0000000000000"
            body+="0"+"001"*31+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert len(actual)==len(ref)==33*4096
    assert max(abs(a-b) for a,b in zip(actual,ref))<0.000002,stem
    rig.example("seek",stem+".wav")
    print("WMA Professional independent channels rejoining mid-frame OK")


def rotations(rig):
    # The external decoder rejects mode 11. Decode the same coefficient
    # planes independently and apply a constant orthogonal matrix in PCM.
    fmt=pack("<HHIIHHHHIIII",0x162,2,44100,32000,256,16,18,16,3,0,0,64)
    def rotation_stream(stem,mode):
        data=bytearray()
        for i in range(21):
            body="00000"+mode+"111"+"0"*20+f"{i%8:06b}"+"0"*5+("00"+"1"*26)*2
            for ch in range(2):
                body+="0"+("00"+str((i//(1+ch))%2))*(1+ch)+"0101011"
            body+="00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    rotation_stream("pro-basis","10")
    ref=array.array("f",rig.ff("-i","pro-basis.wav","-f","f32le","-"))
    assert len(ref)==20*4096 and max(map(abs,ref))>0.001
    for angle,signs,mask in [(0,"11","1"),(16,"01","1"),(32,"00","1"),
                             (49,"10","01"+"0"*25),(63,"11","00"+"1"*25)]:
        stem=f"pro-rotation-{angle}"
        rotation_stream(stem,"11"+f"{angle:06b}"+signs+mask)
        theta=math.pi*(32-angle)/64
        x,y=math.cos(theta),math.sin(theta)
        a,b=[1 if v=="1" else -1 for v in signs]
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==len(ref)
        for k in range(0,len(ref),2):
            l,r=ref[k:k+2]
            if mask[:2]!="00":
                l,r=a*x*l-b*y*r,a*y*l+b*x*r
            assert max(abs(actual[k]-l),abs(actual[k+1]-r))<0.000002,stem
        rig.example("seek",stem+".wav")
    rig.check_modes("pro-rotation-16.wav", "pro-custom-stereo")
    rig.check_modes("pro-basis.wav")
    print("WMA Professional signed stereo rotations and masks OK")
    # Embed each custom pair in a three-channel rotation. Two zero-angle
    # rotations leave the silent center channel untouched, so the reference
    # can synthesize the coupled spectrum without using its missing pair mode.
    pairs=[]
    for channels in (2,3):
        stem=f"pro-embed-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,512,16,18,16,
                 3 if channels==2 else 7,0,0,64)
        data=bytearray()
        for i in range(258):
            angle=(i//4)%64
            signs=f"{i%4:02b}"
            mask="0"+"".join(str((j+i//2)%2) for j in range(26)) if i%3 else "1"
            if channels==3:
                matrix="11111"+f"{angle:06b}"+"100000"*2+signs+"1"
            else:
                matrix="11"+f"{angle:06b}"+signs
            body="00000"+matrix+mask+("11" if channels==2 else "110")
            body+="1"+"0"*(10*channels)+f"{i%6:06b}"+"000"+"0"*channels
            body+=("00"+"1"*26)*channels
            for ch in range(2):
                body+="0"+("00"+str((i+ch)%2))*(281+ch*58)+"0101011"
            body+="00"
            if channels==2:
                pairs.append(body)
            packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
            data+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",rig.ff("-i","pro-embed-3.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","pro-embed-2.wav"))
    assert len(ref)==257*2048*3 and len(actual)==257*4096
    assert max(map(abs,ref[2::3]))<1e-7
    for side in (0,1):
        assert max(abs(a-b) for a,b in zip(actual[side::2],ref[side::3]))<0.000002
    rig.ff("-i","pro-embed-2.wav","-c","copy","pro-embed.wma")
    assert rig.example("pcm","pro-embed.wma")==actual.tobytes()
    rig.example("seek","pro-embed-2.wav","pro-embed.wma")
    # At 128 bytes, the full-band and masked rotations take two and
    # three packets respectively. Reuse the independently checked PCM.
    assert padded_frames(rig, "padded-pairs",2,128,pairs)==actual.tobytes()
    rig.check_modes("padded-pairs.wma","pro-custom-stereo","pro-long-span")
    print("WMA Professional all stereo rotations against three-channel PCM OK")


def trims(rig):
    # Trims affect presentation after overlap. The priming frame has
    # no output, so its otherwise valid counts cannot shorten playback.
    for ch in (1,2):
        stem=f"pro-trim-{ch}"
        fmt=pack("<HHIIHHHHIIII",0x162,ch,44100,32000,256,16,18,16,4 if ch==1 else 3,0,0,64)
        data=bytearray()
        count=0
        for i in range(42):
            start=(33,0,500,37,0,2048,0)[i%7]
            tail=(47,3,1547,0,0,0,411)[i%7]
            if i:
                count+=2048-start-tail
            body="0" if ch==2 else ""
            body+="1"+(f"1{start:012b}" if start else "0")+(f"1{tail:012b}" if tail else "0")
            body+="0011" if ch==1 else "00001101"
            body+="0"*(10*ch)+f"{i%19:06b}"+"0"*(5 if ch==2 else 0)
            body+=("00"+"1"*26)*ch+"0"+("00"+str(i%2))*(i+9)+"010101100"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==count*2 and len(ref)==count*ch,(stem,len(ref),count)
        assert max(abs(a-b) for a,b in zip(actual[::3-ch],ref))<0.000002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional leading and trailing trims and seeks OK")


def levels(rig):
    # Long stereo blocks with independent levels. Alternate the transform
    # and coded channels so a seek must restore both overlap tails.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),(32000,2048,25),(44100,2048,26),
                         (48000,2048,26),(96000,4096,28),(192000,8192,28)]:
        stem=f"pro-stereo-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,2,rate,32000,256,16,18,16,3,0,0,64)
        data=bytearray()
        extended=bytearray()
        for i in range(37):
            mask="".join(str((i+j)%2) for j in range(bands))
            transform=("10","01","00"+mask)[i%3]
            used=("10","01","11","11","00")[i%5]
            body="00000"+transform+used
            if used!="00":
                counts=[i%5,(i+2)%5]
                body += "1" + "".join(
                    format(v, f"0{n.bit_length() - 2}b") for v in counts
                )
                body+=f"{(i-14)%64:06b}"+("00000","010110101","001011")[i%3]
                for ch in range(2):
                    body+=f"{(i+ch)%4:02b}"
                    body+="".join(("01","001")[(j+ch)%2] for j in range(bands))
                for ch in range(2):
                    if used[ch]=="1":
                        book=(i+ch)%2
                        body+=str(book)+("100000"+f"{i%16:04b}")*counts[ch]
                        body += ("000" if ch == 0 else "001") * 67 + (
                            "0101011",
                            "1111111",
                        )[book]
            body+="00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
            if rate==32000:
                # Add opaque side data before the same coded spectrum.
                # Direct and escaped lengths include a zero-width escape.
                size=(1,2,3,1,87,394,512)[i%7]
                width=(size-1).bit_length()
                tail=f"{size-1:0{width}b}" if width else ""
                code=f"{size:02b}" if i%7<3 else "00"+f"{width:04b}"+tail
                extra=body[:2]+"1"+code+"1"*size+body[3:]
                bits=packet[:18]+f"{len(extra)+12:012b}"+extra
                extended+=int(bits.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==len(ref)==72*n and max(map(abs,ref))>0.001,stem
        error=max(abs(a-b) for a,b in zip(actual,ref))
        assert error<0.000002,(stem,error)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        if rate==32000:
            fmt=fmt[:-2]+pack("<H",0x20c6)
            wave = (
                b"WAVEfmt "
                + pack("<I", len(fmt))
                + fmt
                + b"data"
                + pack("<I", len(extended))
                + extended
            )
            (rig.root / "pro-base.wav").write_bytes(
                b"RIFF" + pack("<I", len(wave)) + wave
            )
            rig.ff("-i","pro-base.wav","-c","copy","-packet_size","512","pro-base.wma")
            for ext in (".wav",".wma"):
                assert rig.example("pcm","pro-base"+ext)==actual.tobytes()
            rig.check_modes("pro-base.wav","pro-base-only")
            rig.example("seek","pro-base.wav","pro-base.wma")
    print("WMA Professional stereo, channel gains, band masks and seeks OK")


def runs(rig):
    # Every ordinary run/level code with both signs. Read only the code
    # bits from the project table. The oracle supplies positions and levels.
    tables = (
        (Path(__file__).resolve().parents[2] / "src/wmapro_vlc.txt")
        .read_text()
        .splitlines()
    )
    for book in range(2):
        stem=f"pro-book-{book}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,128,16,18,16,4,0,0,64)
        words = [
            bin(int(pair.split(":")[0], 16))[3:]
            for pair in tables[book].split()
        ]
        end,esc=[("0101011","01001010"),("1111111","111100010")][book]
        data=bytearray()
        codes=[word for word in words if word not in (end,esc)]
        assert len(codes)==(270,242)[book]
        for i,code in enumerate(codes*2):
            body="00011"+"0"*18+"1"*26+str(book)+code+str(int(i>=len(codes)))+end+"00"
            packet=f"{i%16:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
            data+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==(2*len(codes)-1)*4096
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
    print("All 512 WMA Professional run/level pairs with both signs OK")
    # The second band changes level while the first stays fixed. Place
    # eight unit coefficients on each side of the 44.1 kHz boundary.
    scale_codes = [
        bin(int(pair.split(":")[0], 16))[3:] for pair in tables[2].split()
    ]
    assert len(scale_codes)==121
    stem="pro-all-scales"
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,128,16,18,16,4,0,0,64)
    data=bytearray()
    for i,code in enumerate(scale_codes):
        body="00011"+"0"*18+"1"+code+"1"*24+"0"+"000"*16+"010101100"
        packet=f"{i%16:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
        data+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert len(actual)==2*len(ref)==120*4096
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.00000002
    assert actual.tobytes()==rig.example("pcm",stem+".wma")
    rig.example("seek",stem+".wav",stem+".wma")
    print("All 121 WMA Professional scale differences and seeks OK")
    return tables


def changes(rig, tables):
    # A flat first envelope followed by sparse changes over a unit spectrum.
    # Sweep every prefix with both signs, then exercise the explicit run,
    # the final band (no terminator) and multiple changes in one block.
    stem="pro-scale-updates"
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,512,16,18,16,4,0,0,72)
    words=[bin(int(pair.split(":")[0],16))[3:] for pair in tables[6].split()]
    esc="100001100"
    updates = [
        word + sign + "01"
        for sign in "01"
        for word in words
        if word not in (esc, "01")
    ]
    assert len(updates)==236
    updates+=["01","11011101",esc+"0000011100110101",esc+"00000011110010","01"]
    data=bytearray()
    for i,update in enumerate(updates):
        body="1100011"+"0"*15+f"{i%4:02b}"+"1"*26+"00101011"
        body+="0011"+"0"*15+"1"+update+"0"+"000"*1000+"010101100"
        packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
        data+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert (
        len(actual) == 2 * len(ref) == (len(updates) - 1) * 4096
        and max(map(abs, ref)) > 0.001
    )
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
    rig.example("seek",stem+".wav")
    print("WMA Professional sparse scale updates and seeks OK")
    # Long VLC prefixes and escaped magnitudes of all three widths.
    # Use a high bin after the short runs to check the size-dependent run.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),(44100,2048,26),
                         (96000,4096,28),(192000,8192,28)]:
        stem=f"pro-escape-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,256,16,18,16,4,0,0,64)
        data=bytearray()
        for i in range(34):
            book=i%2
            esc=("01001010","111100010")[book]
            body="00011"+"0"*(n.bit_length()-2)+"10000100"+"1"*bands+str(book)
            body += ("010000111010001001001", "1111110011110000000100")[
                book
            ] + str(i // 2 % 2)
            long_run="110"+format(n//2,f"0{n.bit_length()-1}b")
            for j,run in enumerate(["0","1000","1001","1010","1011",long_run]):
                width=8*(1+j%3)
                value=(137,327,672)[j%3]+i
                body += (
                    esc
                    + "1" * (width // 8 - 1)
                    + "0"
                    + format(value, f"0{width}b")
                    + run
                    + str((j + i) % 2)
                )
            body+=("0101011","1111111")[book]+"00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==66*n and max(map(abs,ref))>0.001,stem
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional escaped runs, magnitudes and seeks OK")
