"""Packed ASF audio, WMA Standard windows and low bit rates."""
import array
import math
import subprocess as sp


def audio(rig):
    # Force both fragmented and multi-object ASF packets.
    for codec in ("pcm_s16le","pcm_mulaw","mp2","mp3","ac3"):
        name=f"audio-{codec}.asf"
        rig.ff("-f","lavfi","-i",
           "sine=frequency=901:duration=2:sample_rate=48000",
           "-ac","2","-c:a",codec,"-packet_size","512",name)
        actual=array.array("f",rig.example("pcm",name))
        ref=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        assert len(actual)==len(ref)>180000,(name,len(actual),len(ref))
        rms=math.sqrt(sum((a-b)**2 for a,b in zip(actual,ref))/len(ref))
        assert rms<0.0001,(name,rms)
        rig.example("seek",name)
    print("ASF fragmented and packed audio, PCM comparison and seek OK")
    # Fixed-size WMA Standard frames. Cross multiple indexed read windows
    # with two distinct channels, fragmented payloads and mono noise.
    fixed=[(1,8000,1),(1,22050,2),(1,44100,2),(2,22050,1),
                            (1,11025,1),(1,12000,2),(1,16000,1),
                            (1,24000,2),(1,32000,2),(1,48000,1),
                            (2,11025,2),(2,12000,1),(2,16000,2),(2,24000,1),
                            (2,32000,2),(2,44100,2),(2,48000,1),(2,48000,2)]
    low=[(1,r,c,k) for r in (8000,11025,12000,16000,22050,24000,44100,48000)
         for c in (1,2) for k in (24,28)]+[(1,22050,2,32),(1,24000,2,40)]
    low.extend(
        (1, 32000, c, k)
        for c in (1, 2)
        for k in (24, 28, 32, 38, 39, 40, 48, 51, 52, 56)
    )
    low.extend(
        (2, r, c, k)
        for r in (8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000)
        for c in (1, 2)
        for k in (24, 28)
    )
    for version,rate,ch,k in [(v,r,c,128) for v,r,c in fixed]+low:
        name=f"audio-v{version}-{rate}-{ch}"+(f"-{k}" if k!=128 else "")
        source = (
            f"anoisesrc=seed=53:r={rate}:d=1.1:a=0.2"
            if ch == 1
            else (
                "aevalsrc=0.1*sin(2*PI*410*t)|"
                f"0.12*sin(2*PI*620*t):s={rate}:d=1.1"
            )
        )
        rig.ff("-f","lavfi","-i",source,
           "-c:a",f"wmav{version}","-b:a",f"{k}k",name+".wav")
        rig.ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        actual=array.array("f",rig.example("pcm",name+".wma"))
        ref=array.array("f",rig.ff("-i",name+".wma","-f","f32le","-"))
        assert len(actual)==2*len(ref)//ch and len(ref)>rate//2
        assert (
            max(
                abs(x - ref[i // 2 * ch + i % ch]) for i, x in enumerate(actual)
            )
            < 0.00002
        ), name
        assert actual.tobytes()==rig.example("pcm",name+".wav")
        rig.example("seek",name+".wav",name+".wma")
    print("WMA Standard v1/v2 PCM, ASF fragments and indexed seeking OK")
    # Repeatable test for externally supplied reference PCM exports.
    for version in (1,2):
        encoded=f"audio-v{version}-44100-2.wma"
        reference=f"reference-v{version}.wav"
        rig.ff("-i",encoded,"-c:a","pcm_s16le",reference)
        rig.example("compare_pcm",encoded,reference)
        data=bytearray((rig.root/reference).read_bytes())
        data[data.index(b"data")+8+12345*4+1]^=32
        (rig.root/reference).write_bytes(data)
        exe=rig.binary("compare_pcm")
        mismatch = sp.run(
            [exe, rig.root / encoded, rig.root / reference], capture_output=True
        )
        assert (
            mismatch.returncode and b"frame 12345, channel 1" in mismatch.stderr
        )
    print("PCM reference comparison and mismatch location OK")


def spectral(rig):
    # WMA1 below the test encoder's 24 kb/s floor. Use explicit LSP
    # indices, one active noise band and five run/level coefficients.
    for rate,kbps,ch,bands in [
        (8000,8,1,0),(8000,10,2,4),(8000,11,2,3),(8000,12,2,3),(8000,13,2,0),
        (11025,8,1,2),(12000,8,1,4),(12000,10,1,2),(16000,8,1,7),
        (16000,9,1,4),(16000,16,2,7),(16000,17,2,4),(22050,12,1,3),
        (22050,16,1,2),(24000,14,1,4),(24000,15,1,3),(24000,20,1,2),
        (32000,8,1,3),(32000,20,1,2),(44100,8,1,4),(48000,8,1,2),
        (48000,28,1,2),(48000,29,1,2)]:
        name=f"speech-rate-{rate}-{kbps}-{ch}"
        wave=bytearray((rig.root/f"audio-v1-{rate}-1-24.wav").read_bytes())
        start=wave.index(b"data")+8
        n=512 if rate<=16000 else 1024 if rate<=32000 else 2048
        stride=kbps*125*n//rate
        wave[22]=ch
        wave[28:32]=(kbps*125).to_bytes(4,"little")
        wave[32:34]=stride.to_bytes(2,"little")
        wave[40]=0
        frames=bytearray()
        for j in range(10):
            packet=("1" if ch==1 else "010")+"0111100"
            if bands:
                packet+="1"+"0"*(bands-1)+"0101111"
            packet+="".join(format((j*(2*k+1)+k*k)%(1<<width),f"0{width}b")
                            for k,width in enumerate([3]+[4]*7+[3]*2))
            packet+="000"*5+("011110" if rate<32000 else "111101")
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        (rig.root/(name+".wav")).write_bytes(wave)
        rig.ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        ref=array.array("f",rig.ff("-i",name+".wav","-f","f32le","-"))
        samples=array.array("f",rig.example("pcm",name+".wma"))
        assert len(samples)==18*n and len(ref)==9*n*ch and max(ref)>0.001
        assert (
            max(
                abs(x - ref[i // 2 * ch + i % ch])
                for i, x in enumerate(samples)
            )
            < 0.00002
        ), name
        rig.example("seek",name+".wav",name+".wma")
    print("WMA1 low-rate noise boundaries and indexed seek OK")
    # Noise flags measured with low-rate WMA2 line spectral pairs.
    # The sample rate controls the grid, even when the noise cutoff
    # comes from a neighboring rate.
