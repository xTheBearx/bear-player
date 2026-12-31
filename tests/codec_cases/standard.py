"""WMA Standard window changes, noise bands and envelope reuse."""
import array
import math
from pathlib import Path
from struct import pack


def check_wma1_split(rig, stem, fmt, layout, packets, raw, group):
    full, sizes, width = layout
    # Start the last frame of each group just before a packet boundary.
    # Vary the break inside the window codes, gain and exponents.
    rate=int.from_bytes(fmt[4:8],"little")
    avg=int.from_bytes(fmt[8:12],"little")
    offset_bits=((avg*full+rate//2)//rate).bit_length()+4
    records=[]
    for i in range(0,len(packets),group):
        prefix="" if i==0 else f"{sizes[i-1]:0{width}b}{sizes[i]:0{width}b}"
        data=prefix+"".join(packets[i:i+group])
        tail=packets[i+group-1]
        cut=len(data)-len(tail)+min(len(tail)-1,[1,3,7,17,39][(i//group)%5])
        records.append((data[:cut],data[cut:]))
    stride=int.from_bytes(fmt[12:14],"little")*group
    capacity=stride*8-8-offset_bits
    data=bytearray()
    carry=""
    for i,(head,rest) in enumerate(records+[("0","")]):
        length=capacity-len(head)
        assert len(carry)<=length<1<<offset_bits
        count=group if i<len(records) else 1
        packet = (
            f"{i % 16:04b}{count:04b}{length:0{offset_bits}b}"
            + carry.ljust(length, "0")
            + head
        )
        data+=int(packet,2).to_bytes(stride,"big")
        carry=rest
    split=bytearray(fmt)
    split[12:14]=pack("<H",stride)
    split[20]|=2
    body = (
        b"WAVEfmt "
        + pack("<I", len(split))
        + split
        + b"data"
        + pack("<I", len(data))
        + data
    )
    name=stem+f"-split-{group}"
    (rig.root/(name+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
    rig.ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
    assert (
        raw
        == rig.example("pcm", name + ".wav")
        == rig.example("pcm", name + ".wma")
    ), name
    rig.example("seek",name+".wav",name+".wma")


def noise(rig):
    for rate,kbps,ch,bands in [
            (8000,8,1,0),(8000,10,2,4),(8000,11,2,3),(8000,13,2,0),
            (11025,8,1,2),(12000,8,1,3),(16000,8,1,7),(16000,9,1,4),
            (16000,16,2,7),(16000,17,2,4),(22050,12,1,3),(22050,16,1,2),
            (24000,14,1,3),(24000,18,1,2),(32000,8,1,2),(32000,20,1,2),
            (44100,8,1,4),(48000,8,1,3),(48000,28,1,3)]:
        name=f"low-v2-{rate}-{kbps}-{ch}"
        n=512 if rate<=16000 else 1024 if rate==22050 else 2048
        stride=kbps*125*n//rate
        fmt=pack("<HHIIHHH",0x161,ch,rate,kbps*125,stride,16,10)+bytes(10)
        frames=bytearray()
        for j in range(10):
            packet=("1" if ch==1 else "010")+"0111100"
            if bands:
                packet+="1"+"0"*(bands-1)+"0101111"
            packet+="".join(format((j*(2*k+1)+k*k)%(1<<width),f"0{width}b")
                            for k,width in enumerate([3]+[4]*7+[3]*2))
            packet+="000"*5+("011110" if rate<32000 else "111101")
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(frames))
            + frames
        )
        (rig.root/(name+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",rig.ff("-i",name+".wav","-f","f32le","-"))
        samples=array.array("f",rig.example("pcm",name+".wav"))
        assert len(samples)==18*n and len(ref)==9*n*ch and max(ref)>0.00001
        assert (
            max(
                abs(x - ref[i // 2 * ch + i % ch])
                for i, x in enumerate(samples)
            )
            < 0.000002
        ), name
        rig.ff("-i",name+".wav","-c","copy",name+".wma")
        assert rig.example("pcm",name+".wma")==samples.tobytes()
        rig.example("seek",name+".wav",name+".wma")
    print("WMA2 low-rate noise substitution and indexed seeks OK")


def seeking(rig):
    # Cross the seek checkpoint with three window sizes at 8 kHz.
    for kb,ch in [(8,1),(12,1),(16,1),(20,1),(13,2),(23,2)]:
        name=f"speech-variable-{kb}"
        wave=bytearray((rig.root/"audio-v1-8000-1-24.wav").read_bytes())
        start=wave.index(b"data")+8
        wave[22]=ch
        stride=kb*8
        wave[28:32]=(kb*125).to_bytes(4,"little")
        wave[32:34]=stride.to_bytes(2,"little")
        wave[40]=12
        sequence=[0,1,2,1,0]*27
        sizes=[s for s in sequence for _ in range(1<<s)]+[0]
        frames=bytearray()
        pos=0
        for shift in sequence:
            packet="0000" if pos==0 else ""
            for sub in range(1<<shift):
                packet += (
                    f"{sizes[pos + 1]:02b}"
                    + ("1" if ch == 1 else "011")
                    + "0110000"
                )
                if shift:
                    packet+="1" if sub==0 else "0"
                if sub==0:
                    packet += ch * "".join(
                        format(pos % 8, f"0{width}b")
                        for width in [3] + [4] * 7 + [3] * 2
                    )
                for channel in range(ch):
                    packet+=("000" if channel==0 else "001")*12+"011110"
                    if ch==2:
                        packet+="0"*(-len(packet)%8)
                pos+=1
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        (rig.root/(name+".wav")).write_bytes(wave)
        rig.ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        ref=array.array("f",rig.ff("-i",name+".wav","-f","f32le","-"))
        samples=array.array("f",rig.example("pcm",name+".wma"))
        assert len(samples)==2*len(ref)//ch==2*134*512 and max(ref)>0.001
        assert (
            max(
                abs(x - ref[i // 2 * ch + i % ch])
                for i, x in enumerate(samples)
            )
            < 0.000002
        ), name
        assert samples.tobytes()==rig.example("pcm",name+".wav")
        rig.example("seek",name+".wav",name+".wma")
    print("WMA1 low-rate mixed windows and indexed seek OK")


def windows(rig):
    # Measured WMA1 alternate VLC layout. Each row specifies the full
    # frame size, full-frame noise flags, and exponent delta counts for
    # successively shorter transforms. Mix the sizes to disambiguate
    # packets which can be parsed under both layouts in isolation.
    for rate,full,noise,deltas in [
            (8000,512,0,[113,63,31]),(11025,512,2,[115,63,31]),
            (12000,512,2,[115,63,31]),(16000,512,4,[117,63,31]),
            (22050,1024,0,[126,101,63,31]),(24000,1024,2,[126,101,63,31]),
            (32000,1024,1,[126,101,63,31]),(44100,2048,0,[126,101,76,51,26]),
            (48000,2048,1,[126,101,76,51,26])]:
        stem=f"alternate-vlc-{rate}"
        stride=round(full*32000/rate)
        width=3 if full==2048 else 2
        fmt=pack("<HHIIHHHHH",0x160,1,rate,32000,stride,16,4,0,13)
        pattern=list(range(len(deltas)))+[1,0]
        # At 44.1 kHz both one- and two-frame reservoir packets exceed
        # the 256-packet startup budget before any channel is active.
        lead=514 if rate==44100 else 40 if rate==16000 else 0
        # At 44.1 kHz the first 32 audible frames fit both layouts.
        # The ordinary grid interprets 102 zero deltas as 34 coefficients.
        flat=32 if rate==44100 else 0
        sequence = [0] * (lead + flat) + pattern * (
            24 if rate in (16000, 44100, 48000) else 4
        )
        packets=[]
        data=bytearray()
        for i,k in enumerate(sequence):
            size=f"{k:0{width}b}"
            packet=size*2 if i==0 else ""
            for j in range(1<<k):
                nxt=k if j+1<(1<<k) else sequence[(i+1)%len(sequence)]
                if i<lead:
                    packet+=f"{nxt:0{width}b}"+"0"
                    continue
                packet+=f"{nxt:0{width}b}"+"1"+f"{46+i%7:07b}"
                if k==0:
                    packet+="0"*noise
                else:
                    if j%2:
                        packet+="0"+("000" if (i+j)%2 else "001")*40+"011110"
                        continue
                    packet+="1"
                if i<lead+flat:
                    packet+="01010"+"0"*deltas[k]
                else:
                    step=(7*i+13*j)%deltas[k]
                    packet+="01010"+"0"*step+"1010"+"0"*(deltas[k]-1-step)
                packet+=("000" if (i+j)%2 else "001")*40+"011110"
            packets.append(packet)
            data+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        body = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        raw=rig.example("pcm",stem+".wav")
        assert raw==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)[::2]
        ref=array.array("f",rig.ff(
            "-i",stem+".wav","-af","asetpts=N/SR/TB",
            "-f","f32le","-"
        ))
        assert len(actual)==len(ref)==(len(sequence)-1)*full
        error=max(abs(a-b) for a,b in zip(actual,ref))
        print(stem,"peak error",error,"signal",max(ref))
        assert error<0.000001 and max(ref)>0.01
        for group in (1,2):
            check_wma1_split(
                rig, stem, fmt, (full, sequence, width), packets, raw, group
            )
    rig.check_modes(stem+"-split-2.wma", "wma1-short-vlc",
                    "wma1-alternate-vlc", "wma1-compact-noise")


def flags(rig):
    # WMA1 LSP short blocks can omit the high-band flags and stop the
    # dither sequence early. Full-size blocks still use the normal grid.
    for rate,full,flags in [(11025,512,2),(12000,512,2),(16000,512,4),
                            (24000,1024,2),(32000,1024,1),(48000,2048,1)]:
        stride=round(full*16000/rate)
        width=3 if full==2048 else 2
        fmt=pack(
            "<HHIIHHHHH",0x160,1,rate,16000,stride,
            16,4,0,20 if width==3 else 12
        )
        for shift in range(1,full.bit_length()-7):
            stem=f"compact-noise-{rate}-{shift}"
            size=f"{shift:0{width}b}"
            silent=(size+"0")*(1<<shift)
            # Delay the first useful layout evidence past packet 16.
            lead = (
                255
                if rate == 16000 and shift == 1
                else 40
                if rate == 12000 and shift == 1
                else 2
            )
            packets=[size*2+silent]+[silent]*(lead-1)
            sizes=[shift]*lead
            for i in range(65 if shift==1 else 7):
                lsp="".join(format((i*(2*j+1)+j*j)%(1<<w),f"0{w}b")
                            for j,w in enumerate([3]+[4]*7+[3]*2))
                block=size+"10101000"+"1"+lsp+"000"*8+"011110"
                short=block+(size+"0")*((1<<shift)-1)
                sizes.extend([shift,0 if i%5==2 else shift])
                if i%5==2:
                    # Signal a full block next, then return to short windows.
                    packets.extend([
                        short[:-width-1]+"0"*(width+1),
                        size+"10101000"+"0"*flags+lsp+"000"*8+"011110",
                    ])
                else:
                    packets.extend([short,silent])
            data = b"".join(
                int(p.ljust(stride * 8, "0"), 2).to_bytes(stride, "big")
                for p in packets
            )
            body = (
                b"WAVEfmt "
                + pack("<I", len(fmt))
                + fmt
                + b"data"
                + pack("<I", len(data))
                + data
            )
            (rig.root / (stem + ".wav")).write_bytes(
                b"RIFF" + pack("<I", len(body)) + body
            )
            rig.ff("-i",stem+".wav","-c","copy",
                "-packet_size","512",stem+".wma")
            raw=rig.example("pcm",stem+".wav")
            assert raw==rig.example("pcm",stem+".wma")
            rig.example("seek",stem+".wav",stem+".wma")
            actual=array.array("f",raw)[::2]
            ref=array.array("f",rig.ff(
                "-i",stem+".wav","-af","asetpts=N/SR/TB",
                "-f","f32le","-"
            ))
            assert len(actual)==len(ref)==(len(packets)-1)*full
            error=max(abs(a-b) for a,b in zip(actual,ref))
            print(stem,"peak error",error,"signal",max(ref))
            assert max(ref)>0.00001 and error<0.000002
            check_wma1_split(rig,stem,fmt,(full,sizes,width),packets,raw,1)
    rig.check_modes(stem+"-split-1.wma", "wma1-short-lsp", "wma1-compact-noise")
    # Exercise WMA1 normalization with a selected noise band at 75% of Nyquist.
    wave=bytearray((rig.root/"audio-v1-48000-1.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    packet="10101000"+"1"+"1011010"+"01010"+"0"*24+"011110"
    wave[start + 2 * stride : start + 3 * stride] = int(
        packet.ljust(stride * 8, "0"), 2
    ).to_bytes(stride, "big")
    (rig.root/"wma1-band.wav").write_bytes(wave)
    expected=array.array("f",rig.ff("-i","wma1-band.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","wma1-band.wav"))
    assert len(actual)==2*len(expected)
    assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002
    # A nonzero high-band gain distinguishes the exact 60% cutoff
    # from other cutoffs that use the same number of flags.
    wave=bytearray((rig.root/"audio-v1-32000-1-24.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    packet="10101000"+"10"+"1011010"+"01010"+"0"*24+"011110110"
    wave[start + 2 * stride : start + 3 * stride] = int(
        packet.ljust(stride * 8, "0"), 2
    ).to_bytes(stride, "big")
    (rig.root/"wma1-band32.wav").write_bytes(wave)
    expected=array.array("f",rig.ff("-i","wma1-band32.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","wma1-band32.wav"))
    assert len(actual)==2*len(expected)
    assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002


def _basic_windows(rig,stem,wave,expected,actual):
    # No private header means fixed LSP windows without a reservoir.
    for length in (16,18):
        basic=wave[:20+length]+wave[20+int.from_bytes(wave[16:20],"little"):]
        basic[16:20]=length.to_bytes(4,"little")
        if length==18:
            basic[36:38]=bytes(2)
        basic[4:8]=(len(basic)-8).to_bytes(4,"little")
        name=f"{stem}-{length}"
        (rig.root/(name+".wav")).write_bytes(basic)
        rig.ff("-i",name+".wav","-c","copy",name+".wma")
        for ext in (".wav",".wma"):
            pcm=array.array("f",rig.ff("-i",name+ext,"-f","f32le","-"))
            assert (
                pcm == expected
                and rig.example("pcm", name + ext) == actual.tobytes()
            ), name
        rig.example("seek",name+".wav",name+".wma")


def _short_pairs(rig,stem,wave,version,start,stride):
    # The short-block LSP curve uses the full-frame frequency grid.
    # Alternate new envelopes with reuse through the smallest windows.
    wave[40 if version==1 else 42]=20
    sequence=[0,1,2,3,4,1,0]*4
    sizes=[s for s in sequence for _ in range(1<<s)]+[0]
    frames=bytearray()
    pos=0
    for shift in sequence:
        packet="000000" if pos==0 else ""
        for sub in range(1<<shift):
            packet+=f"{sizes[pos+1]:03b}"+"10110000"
            if shift:
                packet+="1" if sub==0 else "0"
            if sub==0:
                packet += "".join(
                    format(pos % 8, f"0{width}b")
                    for width in [3] + [4] * 7 + [3] * 2
                )
            packet+="000"*32+"011110"
            pos+=1
        frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
    wave[start:]=frames
    wave[start-4:start]=len(frames).to_bytes(4,"little")
    wave[4:8]=(len(wave)-8).to_bytes(4,"little")
    stem+="-short"
    (rig.root/(stem+".wav")).write_bytes(wave)
    rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
    expected=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wma"))
    assert len(actual)==2*len(expected) and max(expected)>0.00001
    assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.000002,stem
    rig.example("seek",stem+".wav",stem+".wma")
    # Flags 12 and 20 both reach the 128-sample minimum at
    # this bitrate. Check the whole hierarchy against FFmpeg.
    wave[40 if version==1 else 42]=12
    name=stem+"-12.wav"
    (rig.root/name).write_bytes(wave)
    assert rig.ff("-i",name,"-f","f32le","-")==expected.tobytes()
    assert rig.example("pcm",name)==actual.tobytes()
    rig.example("seek",name)


def pairs(rig):
    # Line spectral pairs. Feed all ten indices, varying the envelope
    # independently of the coefficients. Also select a noise band at 16 kHz.
    for version in (1,2):
        for rate in (16000,44100):
            stem=f"lsp-{version}-{rate}"
            rig.ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
               "-c:a",f"wmav{version}","-b:a","128k",stem+"-base.wav")
            wave=bytearray((rig.root/(stem+"-base.wav")).read_bytes())
            start=wave.index(b"data")+8
            stride=int.from_bytes(wave[32:34],"little")
            wave[40 if version==1 else 42]=0
            frames=bytearray()
            for i in range(40):
                indices="".join(format((i*(2*j+1)+j*j)%(1<<width),f"0{width}b")
                                for j,width in enumerate([3]+[4]*7+[3]*2))
                noise = (
                    ("1000" + "0101111" if i % 2 else "0000")
                    if rate == 16000
                    else ""
                )
                packet="10111100"+noise+indices+"000"*120+"011110"
                frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            wave[start:]=frames
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            (rig.root/(stem+".wav")).write_bytes(wave)
            rig.ff("-i",stem+".wav","-c","copy",
                "-packet_size","512",stem+".wma")
            expected=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",rig.example("pcm",stem+".wma"))
            assert len(actual)==2*len(expected) and max(expected)>0.00001
            assert (
                max(abs(x - y) for x, y in zip(actual[::2], expected)) < 0.00002
            ), stem
            rig.example("seek",stem+".wav",stem+".wma")
            _basic_windows(rig,stem,wave,expected,actual)
            if rate==44100:
                _short_pairs(rig,stem,wave,version,start,stride)
    print("WMA1 and WMA2 line spectral pairs and indexed seeks OK")


def band(rig):
    # WMA1 uses single-bin band boundaries. Check the first boundary
    # directly using the cosine sum, independent of the FFT implementation.
    for shift in (1,2,3,4):
        n=2048>>shift
        stem=f"v1-vlc-{n}"
        wave=bytearray((rig.root/"lsp-1-44100-base.wav").read_bytes())
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[40]=13 if shift==4 else 5
        frames=bytearray()
        size=format(shift,"03b" if shift==4 else "02b")
        for i in range(8):
            packet=size*2 if i==0 else ""
            for block in range(1<<shift):
                packet+=size+"1"+"0111011"
                # At 128 samples three adjacent band boundaries coincide.
                packet += (
                    ("1" + "01010" + "1010" + "0" * (20 if n == 128 else 23))
                    if block == 0
                    else "0"
                )
                packet+="000"*6+"011110"
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        pcm=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(pcm) == 7 * 2048 * 2 and pcm.tobytes() == rig.example(
            "pcm", stem + ".wma"
        )
        edge={1024:5,512:2,256:1,128:1}[n]
        def sample(t):
            phase=math.pi*(t+0.5)/n
            value = sum(
                (10 ** (-1 / 16) if j < edge else 1)
                * math.cos((phase + math.pi / 2) * (j + 3.5))
                for j in range(6)
            )
            return value*math.sin(phase/2)*1000*math.sqrt(2/n)/32768
        period=[sample(i)+sample(i+n) for i in range(n)]
        assert (
            max(
                abs(x - period[(i - 1024 + n // 2) % n])
                for i, x in enumerate(pcm[::2][: 6 * 2048])
            )
            < 1e-7
        )
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA1 variable VLC blocks and direct IMDCT comparison OK")


def transitions(rig):
    # Change size twice within a packet, reusing the first envelope across
    # both transitions. The first band covers 5/1024 or 2/512 of the grid.
    for sizes in ((1024,512,512),(512,1024,512)):
        stem=f"v1-transition-{sizes[0]}"
        wave=bytearray((rig.root/"lsp-1-44100-base.wav").read_bytes())
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[40]=5
        frames=bytearray()
        indices=["01" if n==1024 else "10" for n in sizes]
        split_frames=[]
        for i in range(132):
            packet=indices[-1]+indices[0] if i==0 else ""
            for j in range(3):
                packet+=indices[(j+1)%3]+"10111011"
                packet+=("1010101010"+"0"*23) if j==0 and i==0 else "0"
                packet+="000"*6+"011110"
            split_frames.append((indices[-1]+indices[0] if i else "")+packet)
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        period=[0.]*2048
        for j,n in enumerate(sizes):
            edge=(5 if sizes[0]==1024 else 2)*n/sizes[0]
            center=1024+sum(sizes[:j])+n//2
            for t in range(-n,n):
                width=min(n,sizes[j-1 if t<0 else (j+1)%3])
                ramp=max(0.,min(1.,(n+width-abs(2*t+1))/(2*width)))
                phase=math.pi*(1.5+(t+0.5)/n)
                value=sum((10**(-1/16) if k<edge else 1)*math.cos(phase*(k+3.5))
                          for k in range(6))
                period[(center + t) % 2048] += (
                    value
                    * math.sin(math.pi * ramp / 2)
                    * 1000
                    * math.sqrt(2 / n)
                    / 32768
                )
        pcm=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(pcm) == 131 * 2048 * 2 and pcm.tobytes() == rig.example(
            "pcm", stem + ".wma"
        )
        assert (
            max(
                abs(x - period[i % 2048])
                for i, x in enumerate(pcm[::2][:-2048])
            )
            < 1e-7
        )
        rig.example("seek",stem+".wav",stem+".wma")
        # Split inside each of the three size indices, the gain, the
        # first exponent and the coefficient payload. Checkpoint 128
        # must still use the envelope from the very first packet.
        wave[40]=7
        for prefix in (1,3,5,13,18,52):
            carry=8*stride-22-prefix
            output=bytearray()
            tail="0"*carry
            for i,frame in enumerate(split_frames+["0"*prefix]):
                packet=f"{i%16:04b}0001{carry:014b}"+tail+frame[:prefix]
                output+=int(packet,2).to_bytes(stride,"big")
                tail=frame[prefix:].ljust(carry,"0")
            wave[start:]=output+bytes(len(output)%2)
            wave[start-4:start]=len(output).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            name=f"{stem}-split-{prefix}"
            (rig.root/(name+".wav")).write_bytes(wave)
            rig.ff("-i",name+".wav","-c","copy",
                "-packet_size","512",name+".wma")
            assert (
                pcm.tobytes()
                == rig.example("pcm", name + ".wav")
                == rig.example("pcm", name + ".wma")
            )
            rig.example("seek",name+".wav",name+".wma")
    print("WMA1 mixed windows across split packets and checkpoint seeks OK")


def dither(rig):
    # Isolate one WMA1 short transform between silent blocks. Compare
    # dither and a replaced band against a direct cosine sum, including
    # the three omitted coefficients and the high-frequency tail.
    for shift in (1,2):
        n=512>>shift
        stem=f"noise-v1-{n}"
        wave=bytearray((rig.root/"audio-v1-16000-1.wav").read_bytes())
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[40]=5
        size=f"{shift:02b}"
        silence=(size+"0")*(1<<shift)
        # 22 bands, flags at 4, 4.4, 5.3 and 6.4 kHz.
        active=size+"10101000"+"1000"+"0111011"+"1"+"01010"+"0"*21+"011110"
        packet=active+(size+"0")*((1<<shift)-1)
        frames=[size*2+silence,silence,packet,silence,silence]
        wave[start:] = b"".join(
            int(p.ljust(stride * 8, "0"), 2).to_bytes(stride, "big")
            for p in frames
        )
        wave[start-4:start]=len(wave[start:]).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        pcm=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(pcm)==4096 and pcm.tobytes()==rig.example("pcm",stem+".wma")
        seed=1
        spectrum=[]
        for j in range(n):
            seed=(314159*seed+1)%2**32
            value=-(seed if seed<2**31 else seed-2**32)*math.sqrt(3)/2**31
            gain=100 if n//2<=j<round(n*0.55) else 0.02*10**(41/20)
            spectrum.append(value*gain*math.sqrt(2/n)/32768)
        for t in range(2*n):
            phase=math.pi*(t+0.5)/n
            expected=math.sin(phase/2)*sum(v*math.cos((phase+math.pi/2)*(j+0.5))
                                          for j,v in enumerate(spectrum))
            assert abs(pcm[512 - n + 2 * t] - expected) < 1e-8, (
                n,
                t,
                pcm[512 - n + 2 * t],
                expected,
            )
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA1 short-block noise and direct IMDCT comparison OK")


def cutoff(rig):
    # Match the transform length and noise cutoff at two different rates.
    # Step the envelope at 100 Hz in the control and 200 Hz in the short
    # block so both change at the same bin. Alternate no substitution and
    # complete substitution with equal gains (0011 encodes a zero delta).
    for rate,n,kbps,bands,control_flags,short_flags in [
            (16000,512,16,22,4,3),(24000,1024,128,23,2,1)]:
        stem=f"legacy-noise-{rate*2}"
        rig.ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
           "-c:a","wmav1","-b:a","128k",stem+"-base.wav")
        wave=bytearray((rig.root/(stem+"-base.wav")).read_bytes())
        start=wave.index(b"data")+8
        stride=kbps*125*n//rate
        wave[28:32]=(kbps*125).to_bytes(4,"little")
        wave[32:34]=stride.to_bytes(2,"little")
        for short in (False,True):
            frames=bytearray()
            for i in range(12):
                count=short_flags if short else control_flags
                header="1"+f"{40+i:07b}"+str(i%2)*count
                if i%2:
                    header+=f"{54+i:07b}"+"0011"*(count-1)
                envelope="01010"+"0"*short+"1010"+"0"*(bands-2-short)
                packet=header+("1" if short else "")+envelope
                if short:
                    packet = (
                        ("0101" if i == 0 else "")
                        + "01001"
                        + packet
                        + "0" * (25 - bands)
                    )
                else:
                    frames+=bytes(stride)
                packet+="000"*12+("111101" if short and kbps==16 else "011110")
                frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            wave[24:28]=(rate<<short).to_bytes(4,"little")
            wave[40]=(13 if kbps==16 else 5) if short else 1
            wave[start:]=frames
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            (
                rig.root / (stem + (".wav" if short else "-fixed.wav"))
            ).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+"-fixed.wav","-f","f32le","-"))
        # Two discarded packets and the half-window centering offset.
        expected=ref[3*n//2:]+array.array("f",[0])*(n//2)
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        assert len(actual)==2*len(expected) and max(expected)>0.005
        assert max(abs(x-y) for x,y in zip(actual[::2],expected))<1e-7,stem
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA1 short-window VLC and noise against fixed-window PCM OK")


def fixed(rig):
    # Preserve real encoder VLC payloads under variable window headers.
    # Compare against decoding the original fixed-window streams, since
    # the reference decoder disagrees on variable WMA1 band layouts.
    for rate in (8000,11025,12000,16000,22050,24000,32000,44100,48000):
        stem=f"legacy-vlc-{rate}"
        source=stem+"-fixed.wav"
        rig.ff("-f","lavfi","-i",f"anoisesrc=seed=31:r={rate}:d=0.6:a=0.2",
           "-c:a","wmav1","-b:a","128k",source)
        wave=bytearray((rig.root/source).read_bytes())
        start=wave.index(b"data")+8
        length=int.from_bytes(wave[start-4:start],"little")
        stride=int.from_bytes(wave[32:34],"little")
        assert wave[40]==1 and length%stride==0
        wave[40]=5
        wave[32:34]=(stride+1).to_bytes(2,"little")
        frames=bytearray()
        # Two bits each for previous, current and next in the first
        # packet. Only the next size is needed in following packets.
        for i in range(start,start+length,stride):
            body=int.from_bytes(wave[i:i+stride],"big")
            frames+=(body<<(2 if i==start else 6)).to_bytes(stride+1,"big")
        wave[start:]=frames+bytes(len(frames)%2)
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=array.array("f",rig.ff("-i",source,"-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wma"))
        assert len(actual)==2*len(expected) and max(expected)>0.01
        assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002,stem
        assert (
            actual.tobytes()
            == rig.example("pcm", stem + ".wav")
            == rig.example("pcm", source)
        )
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA1 encoder VLC payloads in full-size variable windows OK")


def _widen_runs(codes,payload,n,shift,gain):
    mag_bits=13-sum(gain>=threshold for threshold in (15,32,40,45))
    run_bits=n.bit_length()-1
    pos=0
    k=3
    result=""
    while k<n-n*9//100:
        start=pos
        while payload[start:pos] not in codes:
            pos+=1
            if pos > len(payload):
                raise ValueError("truncated WMA1 coefficient code")
        symbol=codes[payload[start:pos]]
        result+=payload[start:pos]
        if symbol==0:
            break
        if symbol==1:
            result+=payload[pos:pos+mag_bits]+"0"*shift
            pos+=mag_bits
            run=payload[pos:pos+run_bits]
            k+=int(run,2)
            result+=run
            pos+=run_bits
        else:
            k+=(symbol-1)>>8
        result+=payload[pos]
        pos+=1
        k+=1
    return result


def _write_window_pair(rig,stem,wave,inputs,settings):
    fixed,packets,start,stride=inputs
    stereo,rate,target,kbps=settings
    dest_stride=(max(map(len,packets))+7)//8
    variable = b"".join(
        int(p.ljust(8 * dest_stride, "0"), 2).to_bytes(dest_stride, "big")
        for p in packets
    )
    for name, frames, hz, width, flags in [
        (stem + "-control.wav", fixed, rate, stride, 1),
        (stem + ".wav", variable, target, dest_stride, 5),
    ]:
        if stereo and flags==5:
            wave[22:24]=(2).to_bytes(2,"little")
            wave[28:32]=(kbps*250).to_bytes(4,"little")
        wave[24:28]=hz.to_bytes(4,"little")
        wave[32:34]=width.to_bytes(2,"little")
        wave[40]=flags
        wave[start:]=frames+bytes(len(frames)%2)
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/name).write_bytes(wave)


def payload(rig):
    # Repack the fixed run/level payload without changing its coefficients.
    # Only escape positions need extra leading zeroes in a larger frame.
    entries=Path("src/vlc.txt").read_text().splitlines()[89].split()
    codes={bin(int(key,16))[3:]:int(value,16)
           for key,value in (entry.split(":") for entry in entries)}
    # Compare short windows with independently decoded fixed transforms
    # of the same length. Each source packet follows silent transforms.
    for rate, n, shift, bands, target, kbps, stereo in [
        (22050, 1024, 1, 23, 44100, 128, False),
        (8000, 512, 2, 18, 44100, 128, False),
        (8000, 512, 1, 18, 22050, 28, False),
        (8000, 512, 1, 18, 22050, 28, True),
    ]:
        # Below 32 kb/s flag 5 uses a one-bit window index. At 22.05 kHz
        # the full transform spans 1024 samples and has 23 exponent bands.
        full=1024 if target==22050 else 2048
        target_bands=23 if target==22050 else 25
        stem=f"encoded-short-{n}-{kbps}-{1+stereo}"
        source=stem+"-source.wav"
        rig.ff("-f","lavfi","-i",f"anoisesrc=seed=97:r={rate}:d=1.2:a=0.2",
           "-c:a","wmav1","-b:a",f"{kbps}k",source)
        wave=bytearray((rig.root/source).read_bytes())
        start=wave.index(b"data")+8
        length=int.from_bytes(wave[start-4:start],"little")
        stride=int.from_bytes(wave[32:34],"little")
        assert length%stride==0
        fixed=bytearray()
        packets=[]
        size=format(shift,"01b" if kbps<32 else "02b")
        silent=(1<<shift)-1
        for i in range(start,start+length,stride):
            raw=wave[i:i+stride]
            fixed+=bytes(stride*silent)+raw
            body=format(int.from_bytes(raw,"big"),f"0{stride*8}b")
            # Verify the encoder's flat VLC envelope before extending
            # it to the destination grid.
            end=13+bands-1
            assert (
                body[0] == "1"
                and body[1:8] != "1111111"
                and body[13:end] == "0" * (bands - 1)
            )
            packet = (
                (size * 2 if i == start else "")
                + (size + ("000" if stereo else "0")) * silent
                + size
            )
            packet += (
                ("001" if stereo else "1")
                + body[1:8]
                + "1"
                + body[8:end]
                + "0" * (target_bands - bands)
            )
            if stereo:
                # Silent left channel still ends at the next byte boundary.
                packet+="0"*(-len(packet)%8)
            packet+=_widen_runs(codes,body[end:],n,shift,1+int(body[1:8],2))
            packets.append(packet)
        _write_window_pair(rig,stem,wave,(fixed,packets,start,stride),
                           (stereo,rate,target,kbps))
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        reference = array.array(
            "f", rig.ff("-i", stem + "-control.wav", "-f", "f32le", "-")
        )
        actual=array.array("f",rig.example("pcm",stem+".wma"))
        assert actual.tobytes()==rig.example("pcm",stem+".wav")
        # Account for two discarded frames and the centered short window.
        pad=(full-n)//2
        expected=reference[2*(full-n)-pad:]+array.array("f",[0])*pad
        assert len(expected)*2==len(actual) and max(expected)>0.01
        assert (
            max(abs(x - y) for x, y in zip(actual[int(stereo) :: 2], expected))
            < 0.00002
        )
        if stereo:
            assert not any(actual[::2])
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA1 short-window encoder payload comparisons OK")
