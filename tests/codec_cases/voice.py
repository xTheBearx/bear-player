"""Speech excitation, interpolation and postfilter comparisons."""
import array
import math
import random
from struct import pack


def _voice_format(rate):
    private=bytearray(46)
    wide=rate>=16000
    private[18:22]=pack("<I",4096 if wide else 0)
    groups="".join(f"{j//3:03b}" for j in range(17))
    private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
    fmt=pack("<HHIIHHH",10,1,rate,2400,144,16,46)+private
    return fmt


def _adaptive_blocks(rng,m,rate):
    bits=""
    blocks=(2 if m<5 else 4) if m<8 else 2<<((m-8)//3)
    double=[0,2,5][(m-8)%3]
    width=5-(blocks.bit_length()-1)
    for k in range(blocks):
        if m>=8:
            n=(5+(rate>=16000)) if k else (8+(rate>8000)+(rate>16000))
            bits+=f"{rng.getrandbits(n):0{n}b}"
        for track in range(5):
            n=1+width*(1+(track<double))
            bits+=f"{rng.getrandbits(n):0{n}b}"
        bits+=f"{rng.randrange(128):07b}"
    return bits


def _spectral_index(rng,wide,sustained):
    spectral=34 if wide else 24
    # Vary just the low five bits to exercise pitch
    # reinforcement without abrupt spectral changes.
    index = (
        (0x41AE3F ^ rng.getrandbits(5))
        if sustained
        else rng.getrandbits(spectral)
    )
    return f"{index:0{spectral}b}"


def _adaptive_data(rate,mode,sustained):
    rng=random.Random(714 if sustained else 123)
    span=(rate*185+5000)//10000-rate*25//10000
    pitch=span//2
    data=bytearray()
    for i in range(132 if mode>=17 else 9):
        bits=f"{i%16:04b}0000001"+"0"*11+"10"
        for j in range(3):
            if mode<17:
                m=mode
            else:
                m=rng.randrange(*{17:(8,17),18:(3,8),19:(3,17)}[mode])
            bits+=_spectral_index(rng,rate>=16000,sustained)
            if mode>=17 and (i*3+j)%23==6:
                bits+="01"+f"{20:08b}{32:06b}{87:08b}{32:06b}"
                continue
            bits+="11"*(m//3)+f"{m%3:02b}"
            if m<8:
                pitch = (
                    (pitch + rng.randrange(-8, 9)) % span
                    if i % 7
                    else rng.randrange(span)
                )
                n=(span-1).bit_length()
                bits+=f"{pitch:0{n}b}"
            bits+=_adaptive_blocks(rng,m,rate)
        data+=int(bits.ljust(1152,"0"),2).to_bytes(144,"big")
    return data


def _write_voice(rig,stem,rate,data):
    fmt=_voice_format(rate)
    body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)


def _verify_voice(rig,stem,frames,convert):
    raw=rig.example("pcm",stem+".wav")
    if convert:
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        assert raw==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    actual=array.array("f",raw)[::2]
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    assert len(actual)==len(ref)==frames*480
    err=[abs(a-max(-1,min(1,b))) for a,b in zip(actual,ref)]
    rms=math.sqrt(sum(x*x for x in err)/len(err))
    print(stem,"RMS error",rms)
    assert rms<0.00002 and max(ref)>0.01


def _postfilter(rig,key,wave):
    (rig.root/(key+".wav")).write_bytes(wave)
    actual=array.array("f",rig.example("pcm",key+".wav"))[::2]
    ref=array.array("f",rig.ff("-i",key+".wav","-f","f32le","-"))
    assert len(actual)==len(ref)==132*480
    ref=[max(-1,min(1,b)) for b in ref]
    ratio = math.sqrt(
        sum((a - b) ** 2 for a, b in zip(actual, ref)) / sum(b * b for b in ref)
    )
    print(key,"relative RMS",ratio)
    return ratio


def _verify_copy(rig,key):
    rig.ff("-i",key+".wav","-c","copy","-packet_size","1024",key+".wma")
    assert rig.example("pcm",key+".wav")==rig.example("pcm",key+".wma")
    rig.example("seek",key+".wav",key+".wma")


def _adaptive_filters(rig,stem,settings,errors):
    rate,mode,sustained=settings
    wide=rate>=16000
    for preset in ((0,11) if sustained else (0,5,10,11)):
        flags = (
            1
            | (preset << 2)
            | (64 if preset % 2 else 0)
            | ((9 if preset % 3 == 2 else 0) << 7)
        )
        key=f"{stem}-post-{preset}"
        if sustained:
            flags &= ~0x780
        wave=bytearray((rig.root/(stem+".wav")).read_bytes())
        wave[56:60]=pack("<I",flags|(4096 if wide else 0))
        ratio=_postfilter(rig,key,wave)
        assert ratio<(0.001 if sustained else 0.002),key
        errors.append(ratio)
        if preset==11 and mode==19:
            rig.check_modes(key+".wav","voice-adaptive",
                            "voice-fixed","voice-postfilter")
            _verify_copy(rig,key)


def adaptive(rig):
    # Adaptive speech. Cases 17–19 mix frame types, including fixed
    # speech, and seeks across both checkpoint boundaries.
    sustained_errors=[]
    transient_errors=[]
    for rate in [8000,11025,12000,16000,22050]:
        cases = [
            (m, False)
            for m in (range(3, 20) if rate in (8000, 16000) else [17, 18, 19])
        ]
        if rate in (8000,16000):
            cases.extend((m,True) for m in (17,18,19))
        for mode,sustained in cases:
            stem=f"pitch-{rate}-{mode}"+("-sustained" if sustained else "")
            _write_voice(rig,stem,rate,_adaptive_data(rate,mode,sustained))
            _verify_voice(rig,stem,132 if mode>=17 else 9,mode>=17)
            # Use the same pitch transitions and inserted fixed speech
            # to test enhancement and state recovery across checkpoints.
            if mode>=17 and rate in (8000,16000):
                errors=sustained_errors if sustained else transient_errors
                _adaptive_filters(rig,stem,(rate,mode,sustained),errors)

    assert len(sustained_errors)==12 and sum(sustained_errors)/12<0.0002
    assert len(transient_errors)==24 and sum(transient_errors)/24<0.0006


def _offset_blocks(rng,off):
    bits=""
    for block in range(2):
        width=12 if block or off<54 else 10
        bits+=f"{rng.getrandbits(width):0{width}b}"
        bits+=f"{rng.randrange(4):04b}{rng.getrandbits(1):01b}"
        bits+=f"{rng.randrange(64):07b}"
    return bits


def _offset_data(rate,case,sustained):
    rng=random.Random(987)
    data=bytearray()
    first=rate*25//10000
    span=(rate*185+5000)//10000-first
    n=(span-1).bit_length()
    for i in range(132):
        bits=f"{i%16:04b}0000001"+"0"*11+"10"
        for j in range(3):
            k=3*i+j
            bits+=_spectral_index(rng,rate>=16000,sustained)
            pitch = (
                100
                if case == "steady"
                else first + k % 10
                if case == "low"
                else 60 + (k * 3) % 80
            )
            if case=="high":
                pitch=first+span-1-(k%15)
            if case=="mixed" and k%5==2:
                bits+="01"+f"{20:08b}{32:06b}{87:08b}{32:06b}"
                continue
            off=(k*37)%94
            prefix = (
                f"{off:06b}"
                if off < 54
                else f"{54 + (off - 54) // 4:06b}{(off - 54) % 4:02b}"
            )
            bits+="10"+f"{pitch-first:0{n}b}"+prefix
            bits+=_offset_blocks(rng,off)
        data+=int(bits.ljust(1152,"0"),2).to_bytes(144,"big")
    return data


def _offset_filters(rig,stem,case,errors):
    # Each type 2 entry contains both pulse blocks. The last
    # frame of a group cannot look ahead to the next entry.
    wave=bytearray((rig.root/(stem+".wav")).read_bytes())
    for flags in (1,109):
        wave[56]=flags
        key=f"{stem}-post-{flags}"
        ratio=_postfilter(rig,key,wave)
        assert ratio<0.002,key
        errors.append(ratio)
        if flags==109 and case=="mixed":
            _verify_copy(rig,key)


def offsets(rig):

    # Type 2 uses 54 bits after pitch. Cycle through all 94 window offsets.
    window_errors={False:[],True:[]}
    for rate in [8000,11025,12000,16000,22050]:
        cases=["steady","vary","low","high","mixed"]
        enhanced=rate in (8000,16000,22050)
        settings=[False,True] if enhanced else [False]
        for case,sustained in [(c,v) for c in cases for v in settings]:
            stem=f"window-{rate}-{case}"+("-sustained" if sustained else "")
            _write_voice(rig,stem,rate,_offset_data(rate,case,sustained))
            _verify_voice(rig,stem,132,True)
            if enhanced:
                _offset_filters(rig,stem,case,window_errors[sustained])
    for sustained,errors in window_errors.items():
        assert len(errors)==30 and sum(errors)/len(errors)<0.0006


def interpolation(rig):
    _interpolated_voice(rig)
    _fixed_voice(rig)


def _interpolated_voice(rig):
    # Shared spectral indices. Exercise both interpolation tables and offsets.
    for flags in range(0,32768,4096):
        rng=random.Random(321)
        stem="residual-voice-"+str(flags)
        private=bytearray(46)
        private[18:22]=pack("<I",flags)
        groups="".join(f"{j//3:03b}" for j in range(17))
        private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
        rate=16000 if flags&4096 else 8000
        fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
        width=60 if flags&4096 else 48
        data=bytearray()
        for i in range(135):
            bits = (
                f"{i % 16:04b}1000001"
                + "0" * 9
                + "10"
                + f"{rng.getrandbits(width):0{width}b}"
            )
            for j in range(3):
                bits+="01"
                for k in (i*6+j*2,i*6+j*2+1):
                    bits+=f"{k*37%256:08b}{k*11%41:06b}"
            data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
        body = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        raw=rig.example("pcm",stem+".wav")
        assert raw==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)[::2]
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==len(ref)==135*480
        err = math.sqrt(
            sum((a - max(-1, min(1, b))) ** 2 for a, b in zip(actual, ref))
            / len(ref)
        )
        print(stem,"RMS error",err,"peak",max(ref))
        assert err<0.00001 and max(ref)>0.01


def _fixed_voice(rig):
    # WMA Voice fixed excitation. Vary both position and level within
    # a frame and change spectral indices at every frame boundary.
    for flags,group in [
        (0,0),(4096,0),(16384,5),
        (20480,5),(0,6),(0,7),(0xe007ee,7)
    ]:
        stem=f"fixed-voice-{flags}-{group}"
        private=bytearray(46)
        private[18:22]=pack("<I",flags)
        mapping=[j//3 for j in range(17)]
        if group:
            mapping[1]=group
        groups="".join(f"{v:03b}" for v in mapping)
        private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
        rate=16000 if flags&4096 else 8000
        fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
        width=34 if flags&4096 else 24
        code=("11"*group+"00")[:14] if group else "01"
        data=bytearray()
        for i in range(135):
            bits=f"{i%16:04b}0000001"+"0"*9+"10"
            for j in range(3):
                index=((i*3+j)*1442695041)%(1<<width)
                bits+=f"{index:0{width}b}"+code
                for k in (i*6+j*2,i*6+j*2+1):
                    bits+=f"{k*37%256:08b}{k*11%64:06b}"
            data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
        body = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        raw=rig.example("pcm",stem+".wav")
        assert raw==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)[::2]
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==len(ref)==135*480
        err = math.sqrt(
            sum((a - max(-1, min(1, b))) ** 2 for a, b in zip(actual, ref))
            / len(ref)
        )
        print(stem,"RMS error",err,"peak",max(ref))

        assert err<0.00002 and max(ref)>0.5


def enhancement(rig):

    # Compare postfiltered speech with a reference decode, and with
    # the same speech decoded without enhancement.
    post_errors=[]
    for wide in [False,True]:
        for preset in range(12):
            flags = (
                1
                | (preset << 2)
                | (64 if preset % 2 else 0)
                | ((9 if preset % 3 == 2 else 0) << 7)
            )
            flags|=4096 if wide else 0
            stem=f"post-{flags}"
            private=bytearray(46)
            private[18:22]=pack("<I",flags)
            groups="".join(f"{j//3:03b}" for j in range(17))
            private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
            rate=16000 if wide else 8000
            fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
            width=34 if wide else 24
            data=bytearray()
            rng=random.Random(412)
            for i in range(131):
                bits=f"{i%16:04b}0000001"+"0"*9+"10"
                for j in range(3):
                    bits+=f"{rng.getrandbits(width):0{width}b}01"
                    for k in range(2):
                        bits+=(
                            f"{rng.getrandbits(8):08b}"
                            f"{rng.randrange(12,40):06b}"
                        )
                data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
            body = (
                b"WAVEfmt "
                + pack("<I", len(fmt))
                + fmt
                + b"data"
                + pack("<I", len(data))
                + data
            )
            wave=bytearray(b"RIFF"+pack("<I",len(body))+body)
            (rig.root/(stem+".wav")).write_bytes(wave)
            raw=rig.example("pcm",stem+".wav")
            rig.ff("-i",stem+".wav","-c","copy",
                "-packet_size","1024",stem+".wma")
            assert raw==rig.example("pcm",stem+".wma")
            rig.example("seek",stem+".wav",stem+".wma")
            actual=array.array("f",raw)[::2]
            ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
            wave[56]&=254
            (rig.root/"dry.wav").write_bytes(wave)
            dry=array.array("f",rig.example("pcm","dry.wav"))[::2]
            assert len(actual)==len(ref)==len(dry)==131*480
            def relative_error(signal):
                return math.sqrt(
                    sum((a - b) ** 2 for a, b in zip(signal, ref))
                    / sum(b * b for b in ref)
                )

            err=relative_error(actual)
            baseline=relative_error(dry)
            print(
                stem,"relative RMS",round(err,5),
                "dry",round(baseline,5),"peak",round(max(ref),3)
            )
            assert err<0.002 and err<baseline and max(ref)>0.01
            post_errors.append(err)
    assert len(post_errors)==24 and sum(post_errors)/len(post_errors)<0.0006

    rig.check_modes("post-1.wma", "voice-fixed", "voice-postfilter")
    rig.check_modes("dry.wav", "voice-fixed")


def switches(rig):
    # Variable lengths in a single packet, changing between speech and noise.
    # A noise frame has independent excitation. Compare the tail of each
    # speech run after that excitation has decayed.
    private=bytearray(46)
    groups="".join(f"{j//3:03b}" for j in range(17))
    private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
    fmt=pack("<HHIIHHH",10,1,8000,1000,60,16,46)+private
    noise=f"{0x555555:024b}00{40:08b}"
    speech=f"{0x555555:024b}01"+f"{237:08b}{37:06b}{121:08b}{32:06b}"
    data=bytearray()
    for i in range(75):
        bits=f"{i%16:04b}0000010"+"0"*9+"10"+noise+2*speech+"010"+3*speech
        data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
    body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (rig.root/"mixed-voice.wav").write_bytes(b"RIFF"+pack("<I",len(body))+body)
    rig.ff("-i","mixed-voice.wav","-c","copy",
        "-packet_size","1024","mixed-voice.wma")
    raw=rig.example("pcm","mixed-voice.wav")
    assert raw==rig.example("pcm","mixed-voice.wma")
    rig.example("seek","mixed-voice.wav","mixed-voice.wma")
    actual=array.array("f",raw)[::2]
    ref=array.array("f",rig.ff("-i","mixed-voice.wav","-f","f32le","-"))
    assert len(actual)==len(ref)==75*960
    error=max(abs(a-b) for i,(a,b) in enumerate(zip(actual,ref)) if i%960>=800)
    print("mixed speech tail error",error)
    assert error<0.00001


def comfort(rig):

    # WMA Voice comfort noise. Compare the actual excitation sequence
    # with and without enhancement, plus energy and autocorrelation.
    for vi,(idx,gain,flags,keep) in enumerate([
            (0,0,0,480),(0x555555,64,0,480),(0xabcdef,100,16384,480),
            (0x201030,180,0,480),(0x040305,230,0,480),(101,101,0,479),
            (0,64,4096,480),(0x355555555,114,4096,480),
            (0x123456789,134,20480,480),(0xabcdef12,73,4096,321),
            (0x3b4567890,100,4096,480),
            (0x555555,64,109,480),(0x355555555,114,4096|109,480)]):
        stem="comfort"+str(vi)
        private=bytearray(46)
        private[18:22]=pack("<I",flags)
        group=vi%6
        mapping=[j//3 for j in range(17)]
        mapping[0],mapping[3*group]=group,0
        groups="".join(f"{v:03b}" for v in mapping)
        private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
        rate=16000 if flags&4096 else 8000
        fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
        header="10" if keep==480 else f"11{keep:012b}"
        width=34 if flags&4096 else 24
        noise_code="11"*group+"00"
        payload=header+3*f"{idx:0{width}b}{noise_code}{gain:08b}"
        data=b"".join(int((f"{i%16:04b}0000001"+"0"*9+payload).ljust(480,"0"),2)
                      .to_bytes(60,"big") for i in range(135))
        body = (
            b"WAVEfmt "
            + pack("<I", len(fmt))
            + fmt
            + b"data"
            + pack("<I", len(data))
            + data
        )
        (rig.root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        rig.ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        raw=rig.example("pcm",stem+".wav")
        assert raw==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==270*keep and len(ref)==135*keep
        assert actual[::2]==actual[1::2]
        if flags&1:
            # The same noise excitation should be independent of speech
            # strength and tilt, including with the high-pass stage active.
            wave=bytearray((rig.root/(stem+".wav")).read_bytes())
            for hp in (0,9<<7):
                for preset in (1,109):
                    wave[56:60]=pack("<I",(flags&4096)|hp|preset)
                    (rig.root/"noise-preset.wav").write_bytes(wave)
                    pair=(rig.example("pcm","noise-preset.wav"),
                          rig.ff("-i","noise-preset.wav","-f","f32le","-"))
                    if preset==1:
                        baseline=pair
                    else:
                        assert pair==baseline
                if hp==0:
                    plain=baseline
                else:
                    assert all(a!=b for a,b in zip(plain,baseline))
        delta=sum((a-b)**2 for a,b in zip(actual[::2],ref,strict=True))
        relative=math.sqrt(delta/sum(x*x for x in ref))
        print(stem,"noise waveform relative error",relative)
        assert relative<0.0001
        def spectrum(x):
            energy=sum(a*a for a in x)
            return math.sqrt(energy / len(x)), [
                sum(a * b for a, b in zip(x, x[k:])) / energy
                for k in (1, 2, 3, 5, 10, 20, 46, 56, 78, 119)
            ]

        level,corr=spectrum(actual[::2])
        expected,shape=spectrum(ref)
        error=max(abs(a-b) for a,b in zip(corr,shape))
        print(stem,"level ratio",level/expected,"correlation error",error)
        assert abs(level/expected-1)<0.05 and error<0.065
        if keep==480:
            # A fresh position is selected every 160 samples. Compare
            # frame-to-frame variation independently of overall level.
            def variation(signal,rms):
                levels=[math.sqrt(sum(a*a for a in signal[i:i+160])/160)/rms
                        for i in range(0,len(signal),160)]
                mean=sum(levels)/len(levels)
                return math.sqrt(sum((v-mean)**2 for v in levels)/len(levels))
            difference=abs(variation(actual[::2],level)-variation(ref,expected))
            print(stem,"frame RMS variation error",difference)
            assert difference<0.035

    rig.check_modes("comfort0.wma", "voice-noise")
