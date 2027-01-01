"""WMA Professional channel groups, layouts, masks and rotations."""

import array
import math
from struct import pack

from .wma_wave import WmaFormat, mux_wma, padded_frames, wave_bytes


def _group_transform(i,channels):
    bands="".join(str((j+i)%2) for j in range(26))
    size=min(channels,6)
    tail=["","","10"][channels-size]
    group="1"*size+"0"*(channels-size)
    angles="".join(
        f"{(j*11+i)%64:06b}"
        for j in range(channels*(channels-1)//2)
    )
    signs="".join(str((i+j)%2) for j in range(channels))
    pair="11"+"0"*(channels-2)+("01" if i%2 else "00"+bands)
    pair+=["","","01"][channels-2] if channels<=4 else "1"*(channels-2)+"0"
    transform=["1"*channels+"0",group+"101"+tail,group+"100"+bands+tail,
               pair,pair,"1"*channels+"11"+angles+signs+"1",
               "1"*channels+"11"+angles+signs+"0"+bands][i%7]
    return transform


def _group_frames(channels):
    payload=bytearray()
    for i in range(21):
        transform=_group_transform(i,channels)
        used="".join(str(int((i+j)%3!=0)) for j in range(channels))
        body="00000"+transform+used+"1"+"0"*(10*channels)
        body+=f"{i:06b}"+"001"+"".join(
            "11" if j%2 else "0"
            for j in range(channels)
        )
        for j in range(channels):
            body+="00"+"".join(("01","001")[(k+j)%2] for k in range(26))
        for j,active in enumerate(used):
            if active=="1":
                body+="0"+("00"+str((i+j)%2))*(13+j*3)+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
        payload+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
    return payload


def _compare_mix(speakers, ref, actual, stem):
    order = [j for j in range(11) if speakers & (1 << j)]
    channels = len(order)
    assert len(ref) == 20 * 2048 * channels
    for side in (0,1):
        sources=[order.index(j) for j in (2,4+side,8,9+side) if j in order]
        for frame in range(20):
            def mixed(t):
                k=t*channels
                return (
                    ref[k+side]
                    +sum(ref[k+j] for j in sources)/math.sqrt(2)
                )
            error=max(
                abs(actual[2*t+side]-mixed(t))
                for t in range(frame*2048,(frame+1)*2048)
            )
            assert error<0.000002,(stem,side,frame,error)


def groups(rig):
    # Channel-group masks address only unassigned speakers. Compare the
    # stereo fold against a separate mix of the reference decoder's PCM.
    for channels,speakers in [(3,7),(4,51),(5,55),(6,63),(7,1807),(8,1599)]:
        stem=f"pro-group-{channels}"
        fmt = pack(
            "<HHIIHHHHIIII", 0x162, channels, 44100, 64000, 512, 16,
            18, 16, speakers, 0, 0, 64,
        )
        payload = _group_frames(channels)
        wave = wave_bytes(fmt, payload)
        mux_wma(rig, stem, wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(ref)==20*2048*channels and len(actual)==20*4096
        _compare_mix(speakers, ref, actual, stem)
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


def _shared_scales(channels, bands, j, first):
    body = ""
    for ch in range(channels):
        if j:
            body+=str(int(j==first))
        if j==first:
            body+="00"+"".join(("001","01")[(k+ch)%2] for k in range(bands))
    return body


def _window_flags(depth, shift):
    if shift:
        return "1" * (1 + [0, 1, 6, 14, 45][depth])
    return "100" if depth == 3 else "10"


def _shared_packet(i, channels, depth):
    shift = 0 if i % 5 == 4 else depth
    n = 2048 >> shift
    bands = [26, 26, 23, 19, 14][shift]
    body = _window_flags(depth, shift)
    first = i % 2 if shift else 0
    for j in range(1<<shift):
        body+=_layout_header(channels,j)
        if channels==2:
            body+="10" if i%2 else "01"
        if j<first:
            body+="0"*channels
            continue
        body+="1"*channels+"1"+"0"*((n.bit_length()-2)*channels)
        body+=f"{(i+j)%12:06b}"+("00000" if channels==2 else "")
        body += _shared_scales(channels, bands, j, first)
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
            wave = wave_bytes(fmt, payload)
            mux_wma(rig, stem, wave)
            ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",rig.example("pcm",stem+".wav"))
            assert len(actual)==36*4096 and len(ref)==36*2048*channels
            error=max(
                abs(a-ref[k//2*channels+k%channels])
                for k,a in enumerate(actual)
            )
            assert error<0.000002,(stem,error)
            assert actual.tobytes()==rig.example("pcm",stem+".wma")
            rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional shared subframes and transitions OK")


def _mixed_frames(channels):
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
    return payload


def _mixed_layouts(rig):
    # Mix unequal subframes in one frame. Each of the three possible
    # half-window positions meets both long and short neighbors.
    for channels in (1,2,6):
        stem=f"pro-mixed-windows-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,512,16,18,16,
                 {1:4,2:3,6:63}[channels],0,0,80)
        payload = _mixed_frames(channels)
        wave = wave_bytes(fmt, payload)
        (rig.root/(stem+".wav")).write_bytes(wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==37*4096 and len(ref)==37*2048*channels
        assert max(
            abs(a-b)
            for a,b in zip(actual[::2],ref[::channels])
        )<0.000002
        rig.example("seek",stem+".wav")
    print("WMA Professional mixed subframe sizes OK")


def _escaped_frames(shift, n):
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
            body+=(
                ("1" if j else "")+"00"
                +"1"*[0,26,23,19,14][shift]+str(book)
            )
            esc=["01001010","111100010"][book]
            for k,run in enumerate(
                ("0","1011",
                "110"+format(n//2,f"0{n.bit_length()-1}b"))
            ):
                value=[132,320,686][k]+i
                body+=(
                    esc+"1"*k+"0"
                    +format(value,f"0{8*(k+1)}b")+run+str((i+k)%2)
                )
            body+=["0101011","1111111"][book]
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        payload+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    return payload


def _short_escapes(rig):
    # Escape run widths follow the current transform, even with the
    # same frame length and when the first transform is silent.
    for shift in (1,2,3,4):
        n=2048>>shift
        stem=f"pro-short-escape-{n}"
        fmt = pack(
            "<HHIIHHHHIIII", 0x162, 1, 44100, 16000, 256, 16,
            18, 16, 4, 0, 0, 64+shift*8,
        )
        payload = _escaped_frames(shift, n)
        wave = wave_bytes(fmt, payload)
        (rig.root/(stem+".wav")).write_bytes(wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==23*4096 and max(map(abs,ref))>0.001
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        rig.example("seek",stem+".wav")
    print("WMA Professional short subframe coefficient escapes OK")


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
    wave = wave_bytes(fmt, payload)
    (rig.root/"pro-remap.wav").write_bytes(wave)
    ref=array.array("f",rig.ff("-i","pro-remap.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","pro-remap.wav"))
    assert len(actual)==2*len(ref)==34*4096
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002
    rig.example("seek","pro-remap.wav")
    print("WMA Professional cross-size scale reuse OK")
    _short_escapes(rig)


def masks(rig):
    _independent_masks(rig)
    _independent_center(rig)
    _joined_masks(rig)


def _independent_packets():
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
            body+=(
                ("0" if (i+lengths.index(1024))%7 else "100"+"1"*26)
                if j==2 else "00"+"1"*26
            )
            body+="0"+("00"+str((i+j)%2))*(7+j*11)+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    return data


def _independent_masks(rig):
    # Assign the long window to either channel in either mask order.
    # The other channel has two short windows and its own scale history.
    stem="pro-independent"
    fmt=pack("<HHIIHHHHIIII",0x162,2,44100,32000,256,16,18,16,3,0,0,72)
    data = _independent_packets()
    wave = wave_bytes(fmt, data)
    (rig.root/(stem+".wav")).write_bytes(wave)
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
    wave = wave_bytes(fmt, data)
    (rig.root/(stem+".wav")).write_bytes(wave)
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert len(actual)==35*4096 and len(ref)==35*6144
    assert max(
        abs(a-ref[k//2*3+k%2]-ref[k//2*3+2]/2**0.5)
        for k,a in enumerate(actual)
    )<0.000002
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
    wave = wave_bytes(fmt, data)
    (rig.root/(stem+".wav")).write_bytes(wave)
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert len(actual)==len(ref)==33*4096
    assert max(abs(a-b) for a,b in zip(actual,ref))<0.000002,stem
    rig.example("seek",stem+".wav")
    print("WMA Professional independent channels rejoining mid-frame OK")


def _rotation_cases(rig, rotation_stream, ref):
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


def _embedded_pair(i, channels):
    angle = (i // 4) % 64
    signs = f"{i % 4:02b}"
    mask = (
        "0" + "".join(str((j + i // 2) % 2) for j in range(26))
        if i % 3
        else "1"
    )
    if channels == 3:
        matrix = "11111" + f"{angle:06b}" + "100000" * 2 + signs + "1"
    else:
        matrix = "11" + f"{angle:06b}" + signs
    body = "00000" + matrix + mask + ("11" if channels == 2 else "110")
    body += (
        "1" + "0" * (10 * channels) + f"{i % 6:06b}" + "000" + "0" * channels
    )
    body += ("00" + "1" * 26) * channels
    for ch in range(2):
        body += "0" + ("00" + str((i + ch) % 2)) * (281 + ch * 58) + "0101011"
    body += "00"
    return body


def _write_pairs(rig, pairs):
    for channels in (2,3):
        stem=f"pro-embed-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,512,16,18,16,
                 3 if channels==2 else 7,0,0,64)
        data=bytearray()
        for i in range(258):
            body = _embedded_pair(i, channels)
            if channels==2:
                pairs.append(body)
            packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
            data+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
        wave = wave_bytes(fmt, data)
        (rig.root/(stem+".wav")).write_bytes(wave)


def _check_embedding(rig):
    # Embed each custom pair in a three-channel rotation. Two zero-angle
    # rotations leave the silent center channel untouched, so the reference
    # can synthesize the coupled spectrum without using its missing pair mode.
    pairs=[]
    _write_pairs(rig, pairs)
    ref=array.array("f",rig.ff("-i","pro-embed-3.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","pro-embed-2.wav"))
    assert len(ref)==257*2048*3 and len(actual)==257*4096
    assert max(map(abs,ref[2::3]))<1e-7
    for side in (0,1):
        assert max(
            abs(a-b)
            for a,b in zip(actual[side::2],ref[side::3])
        )<0.000002
    rig.ff("-i","pro-embed-2.wav","-c","copy","pro-embed.wma")
    assert rig.example("pcm","pro-embed.wma")==actual.tobytes()
    rig.example("seek","pro-embed-2.wav","pro-embed.wma")
    # At 128 bytes, the full-band and masked rotations take two and
    # three packets respectively. Reuse the independently checked PCM.
    padded = padded_frames(rig, "padded-pairs", WmaFormat(2, 128), pairs)
    assert padded == actual.tobytes()
    rig.check_modes("padded-pairs.wma","pro-custom-stereo","pro-long-span")
    print("WMA Professional all stereo rotations against three-channel PCM OK")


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
        wave = wave_bytes(fmt, data)
        (rig.root/(stem+".wav")).write_bytes(wave)
    rotation_stream("pro-basis","10")
    ref=array.array("f",rig.ff("-i","pro-basis.wav","-f","f32le","-"))
    assert len(ref)==20*4096 and max(map(abs,ref))>0.001
    _rotation_cases(rig, rotation_stream, ref)
    rig.check_modes("pro-rotation-16.wav", "pro-custom-stereo")
    rig.check_modes("pro-basis.wav")
    print("WMA Professional signed stereo rotations and masks OK")
    _check_embedding(rig)
