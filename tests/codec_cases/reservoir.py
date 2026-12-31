"""WMA frame reservoirs, markers and high-band substitution."""
import array
import math


def frames(rig):

    # Repack 44.1 kHz WMA into superframes. Preserve the v1 stereo
    # channel byte boundaries. Test a silent startup frame and a split
    # first frame with no complete frame in the first packet.
    for version,channels,width,primed in [(1,1,14,True),(1,2,13,True),
            (2,1,14,True),(2,2,13,True),(1,1,14,False),(2,1,14,False),
            (1,2,13,False),(2,2,13,False)]:
        stem=f"reservoir{version}-{channels}-{primed}"
        rig.ff("-f","lavfi","-i","sine=sample_rate=44100:duration=1.1",
           "-ac",str(channels),"-c:a",f"wmav{version}",
           "-b:a","128k",stem+"-source.wav")
        wave=bytearray((rig.root/(stem+"-source.wav")).read_bytes())
        start=wave.index(b"data")+8
        size=int.from_bytes(wave[32:34],"little")
        flag=40 if version==1 else 42
        assert size==743 and wave[flag]==1
        wave[flag]=3
        wave[32:34]=(size+3).to_bytes(2,"little")
        frames = [
            int.from_bytes(wave[i : i + size], "big")
            for i in range(start, len(wave), size)
        ]
        split=120 if version==1 and channels==2 else 121
        tail=8*size-split
        padding=16-width
        output=bytearray()
        for i,frame in enumerate(frames+[0]):
            offset=tail+padding-(channels+1 if primed and not i else 0)
            header=((i%16)<<4)+(2 if primed and not i else 1)
            bits=((header<<width)+offset)<<(8*size+padding)
            if i:
                bits|=(frames[i-1] & ((1<<tail)-1))<<(split+padding)
            bits|=frame>>tail
            output+=bits.to_bytes(size+3,"big")
        wave[start:]=output
        wave[start-4:start]=len(output).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        # For unprimed stereo, the reference tool loses frames on the
        # repacked stream. Compare the unchanged payloads before framing.
        oracle=stem+"-source.wav" if not primed and channels==2 else stem+".wma"
        ref=array.array("f",rig.ff("-i",oracle,"-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wma"))
        assert len(actual)==2*len(ref)//channels and max(ref)>0.05
        assert (
            max(
                abs(x - ref[i // 2 * channels + i % channels])
                for i, x in enumerate(actual)
            )
            < 0.00002
        )
        assert actual.tobytes()==rig.example("pcm",stem+".wav")
        if not primed:
            assert actual.tobytes()==rig.example("pcm",stem+"-source.wav")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA v1/v2 mono and stereo reservoir, PCM and seeks OK")


def substitution(rig):
    # Exercise the two low-rate run/level table pairs, including a
    # mid/side channel with magnitudes greater than 255.
    for version,rate,br in [(1,44100,32),(1,48000,32),(1,48000,80),
                            (2,44100,32),(2,44100,36),
                            (2,44100,48),(2,48000,32),(2,48000,64)]:
        stem=f"low-{version}-{rate}-{br}"
        rig.ff("-f","lavfi","-i",
               "aevalsrc=0.1*sin(2*PI*410*t)|"
               f"0.12*sin(2*PI*620*t):s={rate}:d=1.1",
           "-c:a",f"wmav{version}","-b:a",f"{br}k",stem+".wav")
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=array.array("f",rig.ff("-i",stem+".wma","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wma"))
        assert len(actual)==len(expected) and max(expected)>0.05
        assert max(abs(x-y) for x,y in zip(actual,expected))<0.00002,stem
        rig.example("seek",stem+".wav",stem+".wma")
    # Force several substituted high bands and differential gains.
    # A low-rate encoder can leave every substitution flag clear.
    wave=bytearray((rig.root/"low-2-44100-32.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    for i,offset in enumerate(range(start,len(wave),stride)):
        flags, gains = [
            ("1000", ""),
            ("1111", "0011" * 3),
            ("1010", "0111"),
            ("0011", "111"),
        ][i % 4]
        packet=(
            "010"+"1001000"+flags+"0101010"
            +gains+"0"*21+"1010"+"100"*3+"111101"
        )
        wave[offset : offset + stride] = int(
            packet.ljust(8 * stride, "0"), 2
        ).to_bytes(stride, "big")
    (rig.root/"substitute.wav").write_bytes(wave)
    expected=array.array("f",rig.ff("-i","substitute.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","substitute.wav"))
    assert max(expected)>0.00001 and len(actual)==len(expected)
    assert max(abs(x-y) for x,y in zip(actual,expected))<0.000001
    rig.example("seek","substitute.wav")
    print("Low-bitrate WMA and high-band noise substitution OK")
    # The 0x0d WMA2 compatibility marker is specific to extended headers.
    for rate, ch, extra in [
        (8000, 1, 8),
        (16000, 2, 10),
        (22050, 1, 10),
        (44100, 2, 8),
        (48000, 1, 10),
    ]:
        stem=f"extended-vlc-{rate}"
        rig.ff("-f","lavfi","-i",f"anoisesrc=r={rate}:d=1.1:a=0.2:seed=431",
           "-ac",str(ch),"-c:a","wmav2","-b:a","128k",stem+"-base.wav")
        wave=bytearray((rig.root/(stem+"-base.wav")).read_bytes())
        assert wave[36:38]==bytes([10,0]) and wave[42]==1
        del wave[38+extra:48]
        wave[36]=extra
        wave[16]=18+extra
        wave[42]=13
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=rig.ff("-i",stem+"-base.wav","-f","f32le","-")
        assert expected==rig.ff("-i",stem+".wav","-f","f32le","-")
        actual=rig.example("pcm",stem+".wav")
        assert (
            actual
            == rig.example("pcm", stem + "-base.wav")
            == rig.example("pcm", stem + ".wma")
        )
        rig.example("seek",stem+".wav",stem+".wma")
        print(stem,"fixed VLC marker OK")


def escapes(rig):
    # An escaped run uses the full frame width even in short blocks.
    # Follow it with two more coefficients so a one-bit error propagates.
    for version, rate, counts in [
        (1, 44100, [25, 25, 25, 25, 22]),
        (2, 44100, [25, 25, 17, 15, 12]),
        (2, 22050, [23, 23, 14, 10]),
        (2, 8000, [18, 18, 17]),
        (2, 16000, [22, 21, 17]),
    ]:
        full=2048 if rate==44100 else 1024 if rate==22050 else 512
        width=full.bit_length()-1
        stem=f"escape-v{version}-{rate}"
        rig.ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
           "-c:a",f"wmav{version}","-b:a","128k",stem+"-base.wav")
        wave=bytearray((rig.root/(stem+"-base.wav")).read_bytes())
        if version==2 and full==2048:
            # Six bytes of private data keep flag 13 in variable mode.
            del wave[44:48]
            wave[16]=24
            wave[36]=6
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[38+2*version]=13 if full==2048 else 5
        for shift in range(1,len(counts)):
            size=format(shift,"03b" if full==2048 else "02b")
            name=stem+f"-{shift}"
            frames=bytearray()
            for i in range(9):
                packet=size*2 if i==0 else ""
                for j in range(1<<shift):
                    packet += (
                        size
                        + "1"
                        + "1001010"
                        + ("0000" if rate == 16000 else "")
                        + "1"
                    )
                    packet += (
                        "01010" + "0" * (counts[shift] - 1)
                        if version == 1
                        else "0" * counts[shift]
                    )
                    packet += (
                        "111100000001"
                        + f"{24:09b}{17:0{width}b}"
                        + "0"
                        + "000" * 2
                        + "011110"
                    )
                frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            wave[start:]=frames
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            (rig.root/(name+".wav")).write_bytes(wave)
            rig.ff("-i",name+".wav","-c","copy",
                "-packet_size","512",name+".wma")
            raw=rig.example("pcm",name+".wav")
            assert raw==rig.example("pcm",name+".wma")
            rig.example("seek",name+".wav",name+".wma")
            pcm=array.array("f",raw)[::2]
            assert len(pcm)==8*full and max(pcm)>0.001
            if version==1:
                # Isolate the run width from the legacy exponent-grid ambiguity.
                n=full>>shift
                def sample(t):
                    phase=math.pi*(t+0.5)/n
                    value=sum(m*math.cos((phase+math.pi/2)*(k+20.5))
                              for k,m in enumerate((24,1,1)))
                    return (
                        value
                        * math.sin(phase / 2)
                        * 10 ** (75 / 20)
                        * math.sqrt(2 / n)
                        / 32768
                    )

                period=[sample(t)+sample(t+n) for t in range(n)]
                error = max(
                    abs(x - period[(i - full // 2 + n // 2) % n])
                    for i, x in enumerate(pcm[:-full])
                )
            else:
                ref=array.array("f",rig.ff("-i",name+".wav","-f","f32le","-"))
                assert len(ref)==len(pcm)
                error=max(abs(x-y) for x,y in zip(pcm,ref))
            print(name,"peak error",error)
            assert error<0.000001


def sizes(rig):
    # Exercise all block sizes down to 128 samples. Use both fresh and reused
    # scale factors, crossing the 128-packet random access checkpoint.
    for rate,counts in [(11025,[20,20,17]),(12000,[20,20,17]),
                        (16000,[22,21,17]),
                        (24000,[23,23,23,14,10]),(44100,[25,25,17,15]),
                        (8000,[18,18,17]),(22050,[23,23,14,10]),
                        (32000,[25,25,16,15,11]),
                        (44100,[25,25,17,15,12]),(48000,[25,25,17,15,12])]:
        stem=f"blocks{rate}-{len(counts)}"
        rig.ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
           "-c:a","wmav2","-b:a","128k",stem+"-base.wav")
        wave=bytearray((rig.root/(stem+"-base.wav")).read_bytes())
        start=wave.index(b"data")+8
        size=int.from_bytes(wave[32:34],"little")
        width=3 if len(counts)>4 else 2
        wave[42]=21 if width==3 else 5
        pattern=list(range(len(counts)))+[1,0]
        sequence=pattern*(23 if rate==44100 else 4)
        sizes=[shift for shift in sequence for _ in range(1<<shift)]
        sizes.append(0)
        pos=0
        output=bytearray()
        for shift in sequence:
            packet="0"*(2*width) if pos==0 else ""
            for sub in range(1<<shift):
                packet+=f"{sizes[pos+1]:0{width}b}"+"1"+"1100100"
                packet+="0"*{11025:2,12000:3,16000:4}.get(rate,0)
                if shift:
                    packet+="1" if sub==0 else "0"
                if sub==0:
                    packet+="0"+"100"*(counts[shift]-1)
                packet+=("001" if pos%2 else "000")*32+"011110"
                pos+=1
            output+=int(packet.ljust(size*8,"0"),2).to_bytes(size,"big")
        wave[start:]=output
        wave[start-4:start]=len(output).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=array.array("f",rig.ff("-i",stem+".wma","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wma"))
        assert len(actual)==len(expected)*2 and max(expected)>0.01
        error=max(abs(x-expected[i//2]) for i,x in enumerate(actual))
        print(stem,"peak error",error)
        assert error<0.00002,(stem,error)
        assert actual.tobytes()==rig.example("pcm",stem+".wav")
        rig.example("seek",stem+".wav",stem+".wma")
