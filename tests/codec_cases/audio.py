"""Windows Media timing, DVD, Vorbis and Opus comparisons."""

import array

from .reference import STEREO


def _repeated_frames(rig, version):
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


def _motion_frames(rig, version):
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


def _delayed_tracks(rig):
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


def delays(rig):
    # Cross multiple ASF packets per intra picture, including a partial
    # bottom macroblock row. Exercise independent sound and image seeks.
    for version in (1,2):
        name=f"intra{version}.wmv"
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25:d=0.32",
           "-c:v",f"wmv{version}","-q:v","3","-g","1","-packet_size","512",name)
        rig.compare_video(name,8,True)
        rig.example("seek",name)
        _repeated_frames(rig, version)
        _motion_frames(rig, version)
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
    _delayed_tracks(rig)


def _single_angle(rig):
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


def _dual_angle(rig):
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
    return angles


def _angle_streams(rig):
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


def disc(rig):
    _single_angle(rig)
    angles = _dual_angle(rig)
    from dvd_fixture import interleave
    _angle_streams(rig)
    interleave(angles)
    rig.example(
        "seek",
        "angles/VIDEO_TS.IFO",
        "angles/VTS_01_0.IFO/Title 01 Angle 2.dvd",
    )


def _noise_reference(rig):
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


def _vorbis_channels(rig, name, hz, nc):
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


def dither(rig):
    _noise_reference(rig)
    for hz in (8000,16000,32000,44100,48000):
        for nc in (1,2):
            name=f"noise-{hz}-{nc}.ogg"
            _vorbis_channels(rig, name, hz, nc)
    rig.ff("-i",name,"-c","copy","audio.webm")
    assert rig.example("pcm","audio.webm").startswith(rig.example("pcm",name))
    rig.example("seek","audio.webm")
    print("Vorbis mono/stereo, five rates, Ogg and WebM seek OK")
    _silk(rig)


def _silk_stereo(rig):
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


def _silk_sample(rig, hz, bitrate, ms):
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
    return name


def _silk(rig):
    # Short speech-mode vectors exercise all SILK bandwidths and frame lengths.
    for hz, bitrate, ms in [
        (8000, 9000, 10),
        (12000, 11000, 40),
        (16000, 16000, 60),
        (16000, 16000, 20),
    ]:
        name = _silk_sample(rig, hz, bitrate, ms)
        reference=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",name))
        assert len(actual)==len(reference)*2 and actual[::2]==actual[1::2]
        assert sum(
            (x - y) ** 2 for x, y in zip(actual[::2], reference)
        ) < 0.03 * sum(x * x for x in reference)
        rig.ff("-i",name,"-c","copy",name+".webm")
        assert rig.example("pcm",name+".webm")==actual.tobytes()
        rig.example("seek",name,name+".webm")
    _silk_stereo(rig)


def _opus_waveform(actual, reference, layout, name):
    channels, samples, limit = layout
    assert len(actual) == samples * 2
    assert len(reference) == samples * channels
    for c in range(2):
        x, y = actual[c::2], reference[c % channels::channels]
        assert sum((i - j) ** 2 for i, j in zip(x, y)) < limit * sum(
            j * j for j in y
        ), name


def _celt(rig):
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
        _opus_waveform(a, b, (channels, 34560, 0.04), name)
        rig.ff("-i",name,"-c","copy",name+".webm")
        assert rig.example("pcm",name+".webm")==a.tobytes()
        rig.example("seek",name,name+".webm")
    print("Opus CELT waveform, container trim and seeking OK")


def _hybrid(rig):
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
        _opus_waveform(a, b, (channels, 43200, 0.05), name)
        rig.example("seek",name)
    print("Opus hybrid waveform and seeking OK")


def _surround(rig):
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


def opus(rig):
    _celt(rig)
    _hybrid(rig)
    _surround(rig)
