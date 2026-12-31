"""Windows Media timing, E-AC-3 channel layouts, DVD and Opus comparisons."""
import array
import base64
import math
from pathlib import Path

from hybrid import checksum

from .reference import STEREO


def delays(rig):
    # Cross multiple ASF packets per intra picture, including a partial
    # bottom macroblock row. Exercise independent sound and image seeks.
    for version in (1,2):
        name=f"intra{version}.wmv"
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25:d=0.32",
           "-c:v",f"wmv{version}","-q:v","3","-g","1","-packet_size","512",name)
        rig.compare_video(name,8,True)
        rig.example("seek",name)
        # Three distinct references separated by unchanged P pictures.
        repeated=f"repeat{version}.wmv"
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            "nullsrc=s=160x120:r=25:d=0.40,"
            "geq=lum=64+64*floor(N/4):cb=128:cr=128",
            "-c:v",
            f"wmv{version}",
            "-q:v",
            "3",
            "-g",
            "4",
            repeated,
        )
        rig.compare_video(repeated,10,True)
        rig.example("seek",repeated)
        # Diagonal motion reaches into the cropped bottom of the last
        # macroblock row. Cross an I picture and seek back through its GOP.
        for quality in (3,15,24):
            motion=f"motion{version}-{quality}.wmv"
            rig.ff("-f","lavfi","-i",
               "testsrc2=s=256x192:r=25:d=0.52,crop=160:120:2*n:4*n",
               "-c:v",f"wmv{version}","-q:v",str(quality),
               "-g","8","-packet_size","512",motion)
            rig.compare_video(motion,13,True)
            rig.example("seek",motion)
    rig.ff("-i","intra1.wmv","-i","audio-v2-44100-2.wma","-c","copy",
       "-packet_size","512","mixed.wmv")
    assert rig.example("rgb","mixed.wmv")==rig.example("rgb","intra1.wmv")
    # The two startup blocks place the first decoded WMA sample 93 ms
    # after the first packet in this mux. Audio-only playback starts at PCM.
    assert (
        rig.example("pcm","mixed.wmv")
        ==bytes(4101*8)+rig.example("pcm","audio-v2-44100-2.wma")
    )
    rig.example("seek","mixed.wmv")
    # Delayed audio spans a full 32768-sample window. Delayed video
    # holds one black picture until the first timestamp.
    rig.ff("-i","intra1.wmv","-itsoffset","0.8","-i","audio-v2-44100-2.wma",
       "-c","copy","late-audio.wmv")
    rig.ff("-itsoffset","0.2","-i","intra1.wmv","-i","audio-v2-44100-2.wma",
       "-c","copy","late-video.wmv")
    assert (
        rig.example("pcm","late-audio.wmv")
        ==bytes(35280*8)+rig.example("pcm","mixed.wmv")
    )
    assert (
        rig.example("rgb","late-video.wmv")
        ==bytes(160*120*3)+rig.example("rgb","mixed.wmv")
    )
    rig.example("seek","late-audio.wmv","late-video.wmv")


def channels(rig):
    # Two 48 kHz tones (440 Hz core, 960 Hz extension) sharing one 32 ms
    # interval. The custom map starts after chanmape at bit 52 of stream 1.
    raw=base64.decodebytes(
        (Path(__file__).parents[1]/"fixtures"/"dependent.eac3.b64").read_bytes()
    )
    core,dep=raw[:768],raw[768:]
    def mapped(mask,stream=0):
        bits=int.from_bytes(dep,"big")
        shift=len(dep)*8-68
        bits=(bits&~(65535<<shift))|(mask<<shift)
        data=bytearray(bits.to_bytes(len(dep),"big"))
        data[2]|=stream<<3
        return checksum(data)
    assert mapped(512)==dep
    # E.1.3.2.27. Repackage the stereo core with block offsets just
    # below, at and above the 512-word boundary.
    original=f"{int.from_bytes(core,'big'):0{len(core)*8}b}"
    assert original[107]=="0"
    for words in (511,512,513):
        width=4+(words-1).bit_length()
        offsets="".join(
            f"{pos+5*width:0{width}b}"
            for pos in (2378,3781,4356,4931,5506)
        )
        bits=(
            original[:21]+f"{words-1:011b}"+original[32:107]
            +"1"+offsets+original[108:-16]
        )
        data=checksum(
            bytearray(int(bits.ljust(words*16,"0"),2).to_bytes(words*2,"big"))
        )
        name=f"block-start-{words}.eac3"
        (rig.root/name).write_bytes(data*8)
        pcm=array.array("f",rig.example("pcm",name))
        ref=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        assert len(pcm)==len(ref)==8*1536*2
        assert max(abs(x-y) for x,y in zip(pcm,ref))<0.002
        rig.example("seek",name)
    print("E-AC-3 variable-width block offsets and seeking OK")
    # E.2.7. Signal a left-channel onset in a later frame. Compare to
    # a separate time-domain reconstruction using the original stereo PCM.
    onset,extension=3972,72
    bits=(
        original[:58]+"1"+original[59:107]+"1"
        +f"{onset//4:010b}{extension:08b}"+"0"+original[107:]
    )
    marked=checksum(
        bytearray(int(bits[:len(original)],2).to_bytes(len(core),"big"))
    )
    name="transient.eac3"
    (rig.root/name).write_bytes((marked+core*3)*5)
    (rig.root/"plain.eac3").write_bytes(core*20)
    plain=array.array("f",rig.example("pcm","plain.eac3"))
    actual=array.array("f",rig.example("pcm",name))
    assert len(actual)==len(plain)==20*1536*2
    expected=plain[:]
    pn=256+onset%256
    for base in range(0,len(plain)//2,4*1536):
        start=base+onset-pn-extension-256
        source=base+onset-512-2*pn
        for j in range(base+onset-start):
            fade=min(j/255,(base+onset-start-j-1)/127,1)
            weight=math.sin(math.pi*fade/2)**2
            expected[2*(start+j)]=(
                plain[2*(start+j)]*(1-weight)
                +plain[2*(source+j)]*weight
            )
    assert max(abs(x-y) for x,y in zip(plain,expected))>0.01
    assert max(abs(x-y) for x,y in zip(actual,expected))<0.002
    rig.ff("-i",name,"-c","copy",name+".mkv")
    assert rig.example("pcm",name+".mkv")==actual.tobytes()
    rig.example("seek",name,name+".mkv")
    print("E-AC-3 transient pre-noise correction across frames and seeks OK")
    for mask in (512,40960):
        name=f"dependent-{mask}.eac3"
        (rig.root/name).write_bytes((core+mapped(mask))*8)
        pcm=array.array("f",rig.example("pcm",name))
        # Surround channels are mixed 3 dB lower, without overflow.
        expected=array.array("f",rig.ff("-i",name,*STEREO,"-f","f32le","-"))
        assert len(pcm)==len(expected)==8*1536*2
        assert math.sqrt(
            sum((x-y)**2 for x,y in zip(expected,pcm))/len(pcm)
        )<0.0001
        rig.ff("-i",name,"-c","copy",name+".mkv")
        assert rig.example("pcm",name+".mkv")==pcm.tobytes()
        rig.example("seek",name,name+".mkv")
    (rig.root/"anchors.eac3").write_bytes(raw*258)
    rig.example("seek","anchors.eac3")
    for invalid in [dep,core+dep[:-1],core+mapped(32768)]:
        (rig.root/"bad.eac3").write_bytes(invalid)
        assert b"Unsupported or invalid" in rig.example("check","bad.eac3")
    print(
        "E-AC-3 dependent speaker mapping, packet grouping, "
        "malformed input and seeking OK"
    )


def coupling(rig):
    # Single mono E-AC-3 interval built from a 6600 Hz tone. SPX copies
    # bins starting at 61 into 133..229 and crosses one source wrap.
    spectral = base64.decodebytes(
        (Path(__file__).parents[1]
            / "fixtures" / "spectral.eac3.b64").read_bytes()
    )
    for noisy in (False,True):
        name=f"spectral-{noisy}.eac3"
        data=bytearray(spectral)
        if noisy:
            # Change the five-bit blend field from 31 to zero.
            assert data[13]>>3==31
            data[13]&=7
            data=checksum(data)
        (rig.root/name).write_bytes(data*8)
        output=rig.example("pcm",name)
        assert output==rig.example("pcm",name)
        a=array.array("f",output)[::2]
        ref=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        assert len(a)==len(ref)==12288
        if noisy:
            # The independently seeded noise differs. Compare energy in
            # the full signal and after two first differences.
            for order in range(3):
                ratio=sum(x*x for x in a)/sum(x*x for x in ref)
                assert 0.8<ratio<1.2,(order,ratio)
                a=[x-y for x,y in zip(a,a[1:])]
                ref=[x-y for x,y in zip(ref,ref[1:])]
        else:
            assert math.sqrt(sum((x-y)**2 for x,y in zip(a,ref))/len(a))<0.0001
        rig.example("seek",name)
    print("E-AC-3 spectral extension, attenuation, noise energy and seeking OK")
    # Recode the coupling parameters of one 15.1 kHz stereo frame
    # without changing the exponents, allocation or quantized audio.
    core=base64.decodebytes(
        (Path(__file__).parents[1]/"fixtures"/"coupling.eac3.b64").read_bytes()
    )
    (rig.root/"conventional.eac3").write_bytes(core*8)
    reference=array.array("f",rig.ff("-i","conventional.eac3","-f","f32le","-"))
    bits="".join(f"{x:08b}" for x in core)
    # Coordinate reuse and reserved fields in blocks 1 through 5.
    for offset in (5567,5031,4495,3959,2595):
        assert bits[offset:offset+2]=="00"
        bits=bits[:offset]+"00000"+bits[offset+2:]
    for gain,ratio in [(4,1),(8,0.5),(31,0)]:
        # Table E.2.8, sub-bands 12 through 18. Custom band edges
        # at bins 133, 145, 181 and 217 match the conventional frame.
        header="1"+"1010"+"1100"+"1"+"011011"+"0"
        params="00100"*3+f"{gain:05b}"*3+"0"*19
        encoded=bits[:110]+header+params+bits[173:-18]
        encoded=encoded[:21]+f"{385:011b}"+encoded[32:]
        packet = checksum(
            bytearray(int(encoded.ljust(772 * 8, "0"), 2).to_bytes(772, "big"))
        )
        name=f"ecpl-{gain}.eac3"
        (rig.root/name).write_bytes(packet*8)
        samples=array.array("f",rig.example("pcm",name))
        assert len(samples)==len(reference)==24576
        for channel in (0,1):
            actual=samples[channel::2]
            expected=reference[channel::2]
            if channel==0 or gain==4:
                assert math.sqrt(
                    sum((a-b)**2 for a,b in zip(actual,expected))
                    /len(actual)
                )<0.0001
            measured=math.sqrt(
                sum(a*a for a in actual)/sum(a*a for a in expected)
            )
            assert abs(measured-(ratio if channel else 1))<0.02
        rig.example("seek",name)
    print("Enhanced coupling, gain ratios and coordinate reuse OK")


def hybrid_audio(rig):
    from hybrid import packet as hybrid_packet
    for snr,pointers in [
        (8,(6,3,1)),(9,(8,5,3)),(10,(8,7,5)),
        (15,(11,10,10)),(35,(19,19,19))
    ]:
        for mode in range(4 if snr==15 else 1):
            name=f"hybrid-{snr}-{mode}.eac3"
            (rig.root/name).write_bytes(hybrid_packet(snr,mode,pointers)*4)
            ref=array.array("f",rig.ff("-f","eac3","-i",name,"-f","f32le","-"))
            pcm=array.array("f",rig.example("pcm",name))[::2]
            assert len(pcm)==len(ref)==6144
            error=math.sqrt(sum((a-b)**2 for a,b in zip(pcm,ref))/len(ref))
            assert error<0.00002,(name,error)
            rig.example("seek",name)
    print("E-AC-3 adaptive hybrid transform, vector and all gain modes OK")
    for codec in ("ac3","eac3"):
        for hz in (32000,44100,48000):
            name=f"pair-{hz}.{codec}"
            rig.ff(
                "-f",
                "lavfi",
                "-i",
                "aevalsrc=0.5*sin(440*2*PI*t)|"
                f"0.3*sin(660*2*PI*t):s={hz}:d=0.6",
                "-c:a",
                codec,
                "-b:a",
                "192k",
                name,
            )
            rig.compare_audio(name)
            rig.example("seek",name)
        for fmt in ("matroska","mpegts"):
            mux=codec+"."+fmt
            rig.ff(
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=160x120:d=0.6",
                "-i",
                name,
                "-c:v",
                "libx264",
                "-bf",
                "0",
                "-c:a",
                "copy",
                "-f",
                fmt,
                mux,
            )
            rig.example("seek",mux)
        surround="six."+codec
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=sin(440*2*PI*t)*0.4:s=48000:d=0.6",
            "-ac",
            "6",
            "-b:a",
            "448k",
            "-c:a",
            codec,
            surround,
        )
        rig.example("seek",surround)


def disc(rig):
    rig.ff(
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=160x120:d=0.6",
        "-i",
        "pair-48000.ac3",
        "-c:v",
        "mpeg2video",
        "-c:a",
        "copy",
        "-f",
        "vob",
        "audio.vob",
    )
    rig.example("seek","audio.vob")
    from dvd_fixture import make_disc
    make_disc(rig.root)
    rig.example("seek","VIDEO_TS.IFO")
    from dvd_fixture import make_angles
    angles=rig.root/"angles"
    angles.mkdir()
    (angles/"audio.vob").write_bytes((rig.root/"audio.vob").read_bytes())
    rig.ff("-f","lavfi","-i","testsrc2=s=160x120:d=0.6",
       "-i","pair-48000.ac3","-vf","hflip",
       "-c:v","mpeg2video","-c:a","copy","-f","vob","angles/second.vob")
    make_angles(angles)
    rig.example(
        "seek","angles/VIDEO_TS.IFO",
        "angles/VTS_01_0.IFO/Title 01 Angle 2.dvd"
    )
    from dvd_fixture import interleave
    for filename,transform in [("audio.vob","null"),("second.vob","hflip")]:
        rig.ff(
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=160x120:d=2.4",
            "-f",
            "lavfi",
            "-i",
            "sine=sample_rate=48000:d=2.4",
            "-c:v",
            "mpeg2video",
            "-g",
            "5",
            "-vf",
            transform,
            "-c:a",
            "ac3",
            "-f",
            "dvd",
            "angles/" + filename,
        )
    interleave(angles)
    rig.example(
        "seek",
        "angles/VIDEO_TS.IFO",
        "angles/VTS_01_0.IFO/Title 01 Angle 2.dvd",
    )


def dither(rig):
    # Dither is intentionally independent of the reference decoder.
    rig.ff(
        "-f",
        "lavfi",
        "-i",
        "anoisesrc=seed=33:r=48000:d=0.35:a=0.45",
        "-ac",
        "1",
        "-c:a",
        "ac3",
        "-b:a",
        "96k",
        "dither.ac3",
    )
    a=array.array("f",rig.example("pcm","dither.ac3"))[::2]
    ref=array.array("f",rig.ff("-i","dither.ac3","-f","f32le","-"))
    assert len(a)==len(ref)
    assert abs(sum(x*x for x in a)/sum(x*x for x in ref)-1)<0.02
    assert sum(x*y for x,y in zip(a,ref))/sum(x*x for x in ref)>0.90
    for hz in (8000,16000,32000,44100,48000):
        for nc in (1,2):
            name=f"noise-{hz}-{nc}.ogg"
            rig.ff(
                "-f",
                "lavfi",
                "-i",
                f"anoisesrc=seed=33:r={hz}:d=2.6:a=0.45",
                "-ac",
                str(nc),
                "-c:a",
                "libvorbis",
                name,
            )
            actual=array.array("f",rig.example("pcm",name))
            expected=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
            assert (
                len(actual)==round(hz*2.6)*2
                and len(expected)==round(hz*2.6)*nc
            )
            for channel in range(2):
                a=actual[channel::2]
                ref=expected[channel%nc::nc]
                assert max(abs(x-y) for x,y in zip(a,ref))<0.00001
            rig.example("seek",name)
    rig.ff("-i",name,"-c","copy","audio.webm")
    assert rig.example("pcm","audio.webm").startswith(rig.example("pcm",name))
    rig.example("seek","audio.webm")
    print("Vorbis mono/stereo, five rates, Ogg and WebM seek OK")
    _silk(rig)


def _silk(rig):
    # Short speech-mode vectors exercise all SILK bandwidths and frame lengths.
    for hz, bitrate, ms in [
        (8000, 9000, 10),
        (12000, 11000, 40),
        (16000, 16000, 60),
        (16000, 16000, 20),
    ]:
        name=f"speech-{hz}-{ms}.opus"
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            f"anoisesrc=seed=52:a=0.2:d=1.117:r={hz}",
            "-c:a",
            "libopus",
            "-application",
            "voip",
            "-frame_duration",
            str(ms),
            "-b:a",
            str(bitrate),
            name,
        )
        reference=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",name))
        assert len(actual)==len(reference)*2 and actual[::2]==actual[1::2]
        assert sum(
            (x - y) ** 2 for x, y in zip(actual[::2], reference)
        ) < 0.03 * sum(x * x for x in reference)
        rig.ff("-i",name,"-c","copy",name+".webm")
        assert rig.example("pcm",name+".webm")==actual.tobytes()
        rig.example("seek",name,name+".webm")
    rig.ff(
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.1*sin(2*PI*(329+20*t)*t)|"
        "0.1*sin(2*PI*(437+27*t)*t):d=1.117:s=16000",
        "-c:a",
        "libopus",
        "-application",
        "voip",
        "-b:a",
        "20000",
        "pair.opus",
    )
    reference=array.array("f",rig.ff("-i","pair.opus","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","pair.opus"))
    assert len(actual)==len(reference)
    for c in (0,1):
        a,b=actual[c::2],reference[c::2]
        assert sum((x-y)**2 for x,y in zip(a,b)) < 0.1*sum(x*x for x in b)
    rig.example("seek","pair.opus")
    print("Opus SILK speech, stereo, Ogg and WebM seek OK")


def opus(rig):
    # CELT-only packets, including independent left and right channels.
    for ms,br,channels in [(2.5,64,1),(5,96,1),(10,48,1),(20,64,1),(20,128,2)]:
        source="anoisesrc=seed=9:d=0.72:r=48000:a=0.2"
        if channels==2:
            source=(
                "aevalsrc=0.1*sin(2*PI*312*t)|"
                "0.1*sin(2*PI*420*t):s=48000:d=0.72"
            )
        name=f"celt-{ms}-{channels}.opus"
        rig.ff("-f","lavfi","-i",source,
           "-c:a","libopus","-application","lowdelay",
           "-b:a",f"{br}k","-frame_duration",str(ms),name)
        a=array.array("f",rig.example("pcm",name))
        b=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        assert len(a)==69120 and len(b)==34560*channels
        for c in range(2):
            x,y=a[c::2],b[c%channels::channels]
            assert sum((i - j) ** 2 for i, j in zip(x, y)) < 0.04 * sum(
                j * j for j in y
            ), name
        rig.ff("-i",name,"-c","copy",name+".webm")
        assert rig.example("pcm",name+".webm")==a.tobytes()
        rig.example("seek",name,name+".webm")
    print("Opus CELT waveform, container trim and seeking OK")
    # Full-band speech and mode changes under the voice encoder.
    for ms,br,channels in [(10,24,1),(20,18,1),(20,32,2)]:
        source="anoisesrc=seed=10:d=0.9:r=48000:a=0.25"
        if channels==2:
            source = (
                "aevalsrc=0.1*sin(2*PI*329*t)|0.1*sin(2*PI*437*t):s=48000:d=0.9"
            )
        name=f"hybrid-{ms}-{br}.opus"
        rig.ff("-f","lavfi","-i",source,"-c:a","libopus","-application","voip",
           "-b:a",f"{br}k","-frame_duration",str(ms),name)
        a=array.array("f",rig.example("pcm",name))
        b=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        assert len(a)==86400 and len(b)==43200*channels
        for c in range(2):
            x,y=a[c::2],b[c%channels::channels]
            assert sum((i - j) ** 2 for i, j in zip(x, y)) < 0.05 * sum(
                j * j for j in y
            ), name
        rig.example("seek",name)
    print("Opus hybrid waveform and seeking OK")
    # Compare the family 1 stereo mix, with the center and surrounds
    # 3 dB lower and all weights scaled so that they cannot overflow.
    for layout, ch in [
        ("3.0", 3),
        ("quad", 4),
        ("5.0", 5),
        ("5.1", 6),
        ("6.1", 7),
        ("7.1", 8),
    ]:
        tones = "|".join(
            f"0.08*sin(2*PI*{hz}*t)"
            for hz in [320, 410, 510, 90, 620, 750, 830, 940][:ch]
        )
        name=f"surround-{layout}.opus"
        rig.ff("-f","lavfi","-i",f"aevalsrc={tones}:c={layout}:s=48000:d=0.38",
           "-c:a","libopus","-mapping_family","1","-b:a",f"{64*ch}k",name)
        a=array.array("f",rig.example("pcm",name))
        b=array.array("f",rig.ff("-i",name,*STEREO,"-f","f32le","-"))
        assert len(a)==len(b)==36480
        for c in range(2):
            y=b[c::2]
            error=sum((i-j)**2 for i,j in zip(a[c::2],y))/sum(j*j for j in y)
            assert error<0.01,(name,c,error)
        rig.ff("-i",name,"-c","copy",name+".webm")
        assert rig.example("pcm",name+".webm")==a.tobytes()
        rig.example("seek",name,name+".webm")
