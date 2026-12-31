"""WMA Voice interpolation, enhancement, switching and comfort noise."""

import array
import math
import random
from struct import pack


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
