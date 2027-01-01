"""WMA Professional trimming, levels, escaped runs and changes."""

import array
from pathlib import Path
from struct import pack

from .wma_wave import mux_wma, wave_bytes


def _trimmed_packets(ch):
    data=bytearray()
    count=0
    for i in range(42):
        start=(33,0,500,37,0,2048,0)[i%7]
        tail=(47,3,1547,0,0,0,411)[i%7]
        if i:
            count+=2048-start-tail
        body="0" if ch==2 else ""
        body+=(
            "1"+(f"1{start:012b}" if start else "0")
            +(f"1{tail:012b}" if tail else "0")
        )
        body+="0011" if ch==1 else "00001101"
        body+="0"*(10*ch)+f"{i%19:06b}"+"0"*(5 if ch==2 else 0)
        body+=("00"+"1"*26)*ch+"0"+("00"+str(i%2))*(i+9)+"010101100"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    return data, count


def trims(rig):
    # Trims affect presentation after overlap. The priming frame has
    # no output, so its otherwise valid counts cannot shorten playback.
    for ch in (1,2):
        stem=f"pro-trim-{ch}"
        fmt = pack(
            "<HHIIHHHHIIII", 0x162, ch, 44100, 32000, 256, 16,
            18, 16, 4 if ch==1 else 3, 0, 0, 64,
        )
        data, count = _trimmed_packets(ch)
        wave = wave_bytes(fmt, data)
        (rig.root/(stem+".wav")).write_bytes(wave)
        rig.ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==count*2 and len(ref)==count*ch,(stem,len(ref),count)
        assert max(abs(a-b) for a,b in zip(actual[::3-ch],ref))<0.000002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional leading and trailing trims and seeks OK")


def _stereo_coefficients(i, n, bands):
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
    return body


def _level_frames(rate, n, bands):
    data=bytearray()
    extended=bytearray()
    for i in range(37):
        body = _stereo_coefficients(i, n, bands)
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
    return data, extended


def _check_base_audio(rig, fmt, extended, actual):
    fmt=fmt[:-2]+pack("<H",0x20c6)
    wave = wave_bytes(fmt, extended)
    (rig.root / "pro-base.wav").write_bytes(wave)
    rig.ff(
        "-i", "pro-base.wav", "-c", "copy",
        "-packet_size", "512", "pro-base.wma",
    )
    for ext in (".wav",".wma"):
        assert rig.example("pcm","pro-base"+ext)==actual.tobytes()
    rig.check_modes("pro-base.wav","pro-base-only")
    rig.example("seek","pro-base.wav","pro-base.wma")


def levels(rig):
    # Long stereo blocks with independent levels. Alternate the transform
    # and coded channels so a seek must restore both overlap tails.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),
        (32000,2048,25),(44100,2048,26),
                         (48000,2048,26),(96000,4096,28),(192000,8192,28)]:
        stem=f"pro-stereo-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,2,rate,32000,256,16,18,16,3,0,0,64)
        data, extended = _level_frames(rate, n, bands)
        wave = wave_bytes(fmt, data)
        mux_wma(rig, stem, wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==len(ref)==72*n and max(map(abs,ref))>0.001,stem
        error=max(abs(a-b) for a,b in zip(actual,ref))
        assert error<0.000002,(stem,error)
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
        if rate==32000:
            _check_base_audio(rig, fmt, extended, actual)
    print("WMA Professional stereo, channel gains, band masks and seeks OK")


def _all_scales(rig, tables):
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
    wave = wave_bytes(fmt, data)
    mux_wma(rig, stem, wave)
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert len(actual)==2*len(ref)==120*4096
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.00000002
    assert actual.tobytes()==rig.example("pcm",stem+".wma")
    rig.example("seek",stem+".wav",stem+".wma")
    print("All 121 WMA Professional scale differences and seeks OK")


def _book_frames(book, words, end, esc):
    data=bytearray()
    codes=[word for word in words if word not in (end,esc)]
    assert len(codes)==(270,242)[book]
    for i,code in enumerate(codes*2):
        body=(
            "00011"+"0"*18+"1"*26+str(book)
            +code+str(int(i>=len(codes)))+end+"00"
        )
        packet=f"{i%16:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
        data+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
    return codes, data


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
        codes, data = _book_frames(book, words, end, esc)
        wave = wave_bytes(fmt, data)
        (rig.root/(stem+".wav")).write_bytes(wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==(2*len(codes)-1)*4096
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
    print("All 512 WMA Professional run/level pairs with both signs OK")
    _all_scales(rig, tables)
    return tables


def _escape_records(n, bands):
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
    return data


def _run_escapes(rig):
    # Long VLC prefixes and escaped magnitudes of all three widths.
    # Use a high bin after the short runs to check the size-dependent run.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),(44100,2048,26),
                         (96000,4096,28),(192000,8192,28)]:
        stem=f"pro-escape-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,256,16,18,16,4,0,0,64)
        data = _escape_records(n, bands)
        wave = wave_bytes(fmt, data)
        mux_wma(rig, stem, wave)
        ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",rig.example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==66*n and max(map(abs,ref))>0.001,stem
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        assert actual.tobytes()==rig.example("pcm",stem+".wma")
        rig.example("seek",stem+".wav",stem+".wma")
    print("WMA Professional escaped runs, magnitudes and seeks OK")


def _scale_codes(tables):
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
    return updates


def changes(rig, tables):
    # A flat first envelope followed by sparse changes over a unit spectrum.
    # Sweep every prefix with both signs, then exercise the explicit run,
    # the final band (no terminator) and multiple changes in one block.
    stem="pro-scale-updates"
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,512,16,18,16,4,0,0,72)
    updates = _scale_codes(tables)
    data=bytearray()
    for i,update in enumerate(updates):
        body="1100011"+"0"*15+f"{i%4:02b}"+"1"*26+"00101011"
        body+="0011"+"0"*15+"1"+update+"0"+"000"*1000+"010101100"
        packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
        data+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
    wave = wave_bytes(fmt, data)
    (rig.root/(stem+".wav")).write_bytes(wave)
    ref=array.array("f",rig.ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm",stem+".wav"))
    assert (
        len(actual) == 2 * len(ref) == (len(updates) - 1) * 4096
        and max(map(abs, ref)) > 0.001
    )
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
    rig.example("seek",stem+".wav")
    print("WMA Professional sparse scale updates and seeks OK")
    _run_escapes(rig)
