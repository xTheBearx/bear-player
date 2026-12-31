"""WMA Voice adaptive excitation, offsets and postfilters."""

import array
import math
import random
from struct import pack

from .wma_wave import wave_bytes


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
    (rig.root / (stem + ".wav")).write_bytes(wave_bytes(fmt, data))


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


def _adaptive_cases(rate):
    cases = [
        (m, False)
        for m in (range(3, 20) if rate in (8000, 16000) else [17, 18, 19])
    ]
    if rate in (8000, 16000):
        cases.extend((m, True) for m in (17, 18, 19))
    return cases


def adaptive(rig):
    # Adaptive speech. Cases 17–19 mix frame types, including fixed
    # speech, and seeks across both checkpoint boundaries.
    sustained_errors=[]
    transient_errors=[]
    for rate in [8000,11025,12000,16000,22050]:
        cases = _adaptive_cases(rate)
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


def _relative_pitch(case, first, span, k):
    pitch = (
        100
        if case == "steady"
        else first + k % 10
        if case == "low"
        else 60 + (k * 3) % 80
    )
    if case == "high":
        pitch = first + span - 1 - (k % 15)
    return pitch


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
            pitch = _relative_pitch(case, first, span, k)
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
