"""VC-1 Simple and Main profile prediction and transforms."""


def predicted(prefix,i):
    # Bilinear 1-MV, RAW skip map, all four MV and CBP books.
    m=i%4
    head=prefix+"001100"+"0000"+"00000"+f"{m:02b}"*2+"110"
    mv=["000000","00000","000","000000000000000"][m]
    motion = (
        (head if m != 1 else prefix + "01001" + head[len(prefix) + 6 :])
        + "0"
        + mv
        + f"{i % 4:02b}"
        + "1" * 79
    )
    zero=["010","01","1","0001"][m]
    mask=["000001","001","00001","01"][m]
    residual=head
    for mb in range(80):
        residual+="0"+zero+mask+"0000011001"+("10111" if mb==0 else "")
        residual+=f"{mb%64:06b}010000"
    # Both axes use four-tap filtering. The third P picture
    # references the accumulated motion and residual above.
    mode="1" if i<4 else "001"
    diagonal=["00010","00100","0011","000000000001"][m]
    cubic=prefix+"001100"+mode+"00000"+f"{m:02b}"*2+"1100"+diagonal
    cubic+=f"{i%4:02b}{(i+1)%4:02b}"+"1"*79
    return motion,residual,cubic


def chunk(bits):
    payload = int(bits.ljust((len(bits) + 7) // 8 * 8, "0"), 2).to_bytes(
        (len(bits) + 7) // 8, "big"
    )
    return (
        b"00dc"
        + len(payload).to_bytes(4, "little")
        + payload
        + bytes(len(payload) % 2)
    )


def profiles(rig):
    # Supply our own VC-1 payloads. Use an AVI header as a muxing template
    # since the test encoder does not produce WMV3.
    avi=rig.ff("-f","lavfi","-i","color=s=160x120:r=25","-frames:v","1",
           "-c:v","wmv2","-f","avi","-")
    header=bytearray(avi[:avi.index(b"movi")+4].replace(b"WMV2",b"WMV3"))
    extra=header.index(b"strf")+48
    for profile, tag in [
        (0x06, "simple"),
        (0x46, "main"),
        (0x46, "filtered"),
        (0x46, "overlap"),
    ]:
        header[extra:extra+4]=bytes([profile,0xa9 if tag=="filtered" else 0xa1,
                                     0x82 if tag=="overlap" else 0x80,0x0d])
        movie=bytearray(header)
        anchors=[]
        for i,q in enumerate([3,6,8,9,12,19]):
            high=q<=8
            picture="0"*10+f"{q:05b}"+("0000" if high else "11110")
            # Every block carries AC. Only the very first luma coded flag
            # differs from its predictor. Escape widths persist per picture.
            for mb in range(80):
                picture+=("011100" if mb==0 else "00101")+"0"
                for j in range(6):
                    escape = (
                        ("1111010" if j < 4 else "1110011")
                        if high
                        else "0000011"
                    )
                    picture+=("1" if j<4 else "00")+escape+"001"
                    if mb==j==0:
                        picture+=("101" if q<8 else "0001")+"11"
                    picture+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}{3+(mb+j)%12:05b}"
            anchors.append(picture)
            movie+=chunk(picture)
            for packet in predicted("001",i):
                movie+=chunk(packet)
            # Compressed and RAW all-skip P pictures.
            movie+=chunk("0010011001"+"1010"+"0"*8+"0000110")
            movie+=chunk("0010011001"+"00000"+"0000110"+"1"*80)
        name=f"vc1-{tag}"
        (rig.root/(name+".avi")).write_bytes(movie)
        rig.ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        rig.compare_video(name+".wmv",36)
        rig.example("seek",name+".wmv")
    return header, extra, anchors


def reordering(rig, header, extra, anchors):
    # Decode-order anchors followed by B or BI pictures. The AVI mux
    # template marks even dependent pictures as keys, testing header parsing.
    header[extra:extra+4]=bytes.fromhex("46a1801d")
    for case,(fraction,cubic,choice,mode) in enumerate([
            ("000","0",0,"11"),("000","1",2,"11"),
            ("001","1",0,"11"),("010","1",0,"11"),
            ("000","0",1,"010"),("000","0",1,"0110"),
            ("001","0",1,"0111"),("000","0",None,None)]):
        movie=bytearray(header)
        for i,picture in enumerate(anchors):
            movie+=chunk("0001"+picture[3:])
            if choice is None:
                if i:
                    movie+=chunk("00001111111"+picture[3:])
            else:
                movie+=chunk(predicted("001",i)[choice])
                movie+=chunk(
                    "0000"+fraction+"001100"+cubic
                    +"00000"*2+"0000110"+mode*80
                )
        name=f"bidirectional-{case}"
        (rig.root/(name+".avi")).write_bytes(movie)
        rig.ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        rig.compare_video(name+".wmv",11 if choice is None else 18)
        rig.example("seek",name+".wmv")
    # All 21 BFRACTION codes with a moving anchor in both motion precisions.
    for precision in (0,1):
        movie=bytearray(header)
        for code in range(21):
            i=code%len(anchors)
            fraction=f"{code:03b}" if code<7 else "111"+f"{code-7:04b}"
            movie+=chunk("0001"+anchors[i][3:])
            movie+=chunk(predicted("001",i)[2])
            movie+=chunk(
                "0000"+fraction+"001100"+str(precision)
                +"00000"*2+"0000110"+"11"*80
            )
        name=f"fractions-{precision}"
        (rig.root/(name+".avi")).write_bytes(movie)
        rig.ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        rig.compare_video(name+".wmv",63)
        rig.example("seek",name+".wmv")
    # First macroblock has explicit forward, backward or dual motion.
    # Direct and one-vector residuals carry an escaped coefficient.
    motion=["00"+"000000"+"00"+mode+("01"+mode)*79 for mode in ("0","10","11")]
    residue="000001"+"0000011001"+"10111"+"000000010000"
    motion.extend(["00"+"010"+"11"+"000000"+"00"+"0111"*79,
                   "10"+residue+"11"*79,"00"+"010"+"0"+residue+"010"*79])
    for case,blocks in enumerate(motion):
        movie=bytearray(header)
        for i,picture in enumerate(anchors):
            movie+=chunk("0001"+picture[3:])
            movie+=chunk(predicted("001",i)[1])
            movie+=chunk("0000000"+"001100"+"1"+"00000"*2+"0000110"+blocks)
        name=f"bidirectional-explicit-{case}"
        (rig.root/(name+".avi")).write_bytes(movie)
        rig.ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        rig.compare_video(name+".wmv",18)
        rig.example("seek",name+".wmv")
    # Switch prediction directions between neighbours. A previous
    # one-direction block contributes to both motion predictor planes.
    header[extra:extra+4]=bytes.fromhex("46a1801d")
    for case in range(4):
        movie=bytearray(header)
        for i,picture in enumerate(anchors):
            movie += chunk("0001" + picture[3:]) + chunk(
                predicted("001", i)[1 if case == 0 else 2]
            )
            bits = (
                "0000"
                + ("000", "001", "010", "000")[case]
                + "0011001"
                + "00000" * 2
                + "0000110"
            )
            for mb in range(80):
                mode=("0","10","11")[(mb+i)%3]
                if mb%5==4 and case==3:
                    bits+="11"
                elif mb%4==3 or mode=="11":
                    bits+="01"+mode
                else:
                    bits+="00"+"000000"+f"{(mb+i)%4:02b}"+mode
            movie+=chunk(bits)
        name=f"bidirectional-mix{case}"
        (rig.root/(name+".avi")).write_bytes(movie)
        rig.ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        rig.compare_video(name+".wmv",18)
        rig.example("seek",name+".wmv")


def prediction_bits(tag, kind, overlap, i):
    quant = "10011" if overlap else "001100"
    transform = "1" + f"{kind:02b}" if kind else ""
    bits = "0000000"+quant+"1"+"00000"*2+"0000"+transform+"110"
    first=True
    for mb in range(80):
        if not kind:
            if mb%5==3:
                bits+="11"
                continue
            bits+="00"+("001101" if tag!="ac" else "111")+str(i%2)
            if tag=="ac":
                bits+="11"
            for j in range(6):
                bits+=("01"+str((mb+j)%2)) if j%2 else ("1" if j<4 else "00")
                if tag=="ac":
                    bits+="0000011001"+("10111" if first else "")
                    first=False
                    bits+=f"{(mb+j)%63:06b}{j%2}00101"
        else:
            bits+="10"+"000001"+("01" if kind==3 else "0")
            for k in range(4 if kind==3 else 2):
                bits+="0000011001"+("10111" if first else "")
                first=False
                bits += (
                    format((mb + k) % (16 if kind == 3 else 32), "06b")
                    + str(mb % 2)
                    + "00101"
                )
    return bits


def prediction(rig, header, extra, anchors):
    # Exercise non-skipped B macroblocks. Intra and direct modes share the
    # same anchor pair. The split transforms use alternating residual signs.
    cases = [
        ("intra", 0),
        ("ac", 0),
        ("wide", 1),
        ("tall", 2),
        ("small", 3),
        ("overlap", 0),
    ]
    for tag,kind in cases:
        # ST 421 section 8.4.5.15 disables smoothing in B pictures even
        # with OVERLAP set and a high quantizer on adjacent intra blocks.
        overlap=tag=="overlap"
        code = "46a9821d" if overlap else "46a9881d" if kind else "46a9801d"
        header[extra:extra+4] = bytes.fromhex(code)
        movie=bytearray(header)
        for i,pic in enumerate(anchors):
            movie+=chunk("0001"+pic[3:])
            if not i:
                continue
            bits = prediction_bits(tag, kind, overlap, i)
            movie+=chunk(bits)
        name=f"bidirectional-{tag}"
        (rig.root/(name+".avi")).write_bytes(movie)
        rig.ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        rig.compare_video(name+".wmv",11)
        rig.example("seek",name+".wmv")


def quantizers(rig, header, extra, anchors):
    picture = anchors[-1]
    # ST 421 tables 43–45. Cover fixed, edge, bilevel and explicit
    # quantizers on the same P and B residuals. DQUANT=2 implies all
    # four edges, equivalent to DQUANT=1 with DQPROFILE=00.
    cases = ["0","100010","10100111"+"10110","10111011","11001000",
             "11010001","1111010","1110","010"]
    for case,dq in enumerate(cases):
        header[extra : extra + 4] = bytes.fromhex(
            "46a1901d" if case != 8 else "46a1a01d"
        )
        movie=bytearray(header)
        for i in range(3):
            movie+=chunk("0001"+anchors[-1][3:])
            for direct in (False,True):
                prefix = (
                    "0000000" + "10011" + "1" + "00000" * 2
                    if direct
                    else "001" + "10011" + "1" + "00000"
                )
                bits = prefix+"0000"+dq+"110"
                for mb in range(80):
                    bits+=("10" if direct else "0010")+"000001"
                    if case==6:
                        bits+=str((mb+i)%2)
                    if case==7:
                        bits+=("000","011","11101011")[(mb+i)%3]
                    bits += "0000011001" + (
                        ("10111" if 0 < case < 8 else "000111")
                        if mb == 0
                        else ""
                    )
                    bits+=f"{(mb+i)%64:06b}{mb%2}00101"
                movie+=chunk(bits)
        name=f"bidirectional-dq{case}"
        (rig.root/(name+".avi")).write_bytes(movie)
        rig.ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        if case==8:
            assert rig.example("rgb", name + ".wmv") == rig.example(
                "rgb", "bidirectional-dq1.wmv"
            )
        else:
            rig.compare_video(name+".wmv",9)
        rig.example("seek",name+".wmv")
    # A skipped macroblock still uses a remapped reference. Exercise
    # inversion, signed offsets and clipping before fractional motion.
    header[extra:extra+4]=bytes.fromhex("46a1800d")
    movie=bytearray(header)
    remapped=[]
    for i, (scale, shift) in enumerate(
        [(0, 0), (0, 40), (1, 31), (63, 32), (42, 13), (20, 56)]
    ):
        q=6 if i%2==0 else 19
        primary="001100" if q==6 else "10011"
        mode=["1","01","001","001","000","1"][i]
        fields=primary+"0001"+mode+f"{scale:06b}{shift:06b}"+"00000"+"1000110"
        fields+=("0"+"000"+"00"+"1"*79) if i>=2 else "1"*80
        movie+=chunk(picture)+chunk("001"+fields)
        remapped.append("00"+fields)
    (rig.root/"intensity.avi").write_bytes(movie)
    rig.ff("-i","intensity.avi","-c","copy",
       "-packet_size","512","intensity.wmv")
    rig.compare_video("intensity.wmv",12)
    rig.example("seek","intensity.wmv")
    # Direct B prediction must retain the brightness-adjusted past anchor.
    header[extra:extra+4]=bytes.fromhex("46a1801d")
    movie=bytearray(header)
    for anchor,fields in zip(anchors,remapped):
        movie+=chunk("0001"+anchor[3:])+chunk("001"+fields[2:])
        movie+=chunk("0000000"+"001100"+"1"+"00000"*2+"0000110"+"11"*80)
    (rig.root/"bidirectional-light.avi").write_bytes(movie)
    rig.ff("-i","bidirectional-light.avi","-c","copy","-packet_size","512",
           "bidirectional-light.wmv")
    rig.compare_video("bidirectional-light.wmv",18)
    rig.example("seek","bidirectional-light.wmv")
    header[extra:extra+4]=bytes.fromhex("46a1800d")
    return remapped


def motion_bits(i):
    all_four=i in (2,3)
    mode="100110000" if all_four else "00110001"
    types="1010"+"0"*8 if all_four else "00000"
    fields=mode+types+"00000"+"0000110"
    for mb in range(80):
        four=all_four or mb%3!=2
        skip=mb%5==4
        fields+=("" if all_four else str(int(four)))+str(int(skip))
        if not skip:
            if four:
                fields+="010" if i<4 else "11"
                for j in range(4):
                    code=("000000","000011")[i%2]
                    if i>=4 and j==0:
                        code=("00111","01101")[i%2]
                    fields+=code+f"{(i+j+mb)%4:02b}"
                if i>=4:
                    for k in (0,4,5):
                        fields+="0000011001"+("10111" if mb==k==0 else "")
                        fields+=f"{(mb+k)%64:06b}001111"
            else:
                fields+="000000"+f"{(i+mb)%4:02b}"
    return fields


def mixed_motion(rig, header, picture):
    # Mixed one- and four-vector macroblocks. Four luma deltas
    # share a single chroma predictor. Include skipped neighbours.
    mixed_fields=[]
    movie=bytearray(header)
    for i in range(6):
        fields = motion_bits(i)
        mixed_fields.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (rig.root/"mixed.avi").write_bytes(movie)
    rig.ff("-i","mixed.avi","-c","copy","-packet_size","512","mixed-vc1.wmv")
    rig.compare_video("mixed-vc1.wmv",12)
    rig.example("seek","mixed-vc1.wmv")
    return mixed_fields


def refresh_motion(rig, header, extra, picture):
    # Intra refresh inside P pictures alongside skipped macroblocks.
    refresh=[]
    header[extra:extra+4]=bytes.fromhex("46a9820d")
    movie=bytearray(header)
    for i,q in enumerate([6,8,9,11,12,19]):
        fields=f"{q:05b}"+("0" if q<=8 else "")+"1"+"00000"+"0000110"
        for mb in range(80):
            if mb%5==3:
                fields+="1"
                continue
            fields+="0"+("001101" if i<2 else "111")+str(i%2)
            if i>=2:
                fields+="11"
            for j in range(6):
                fields+=("01"+str((mb+j)%2)) if j%2 else ("1" if j<4 else "00")
                if i>=2:
                    fields+="0000011001"+("000111" if mb==j==0 else "")
                    fields+=f"{(mb+j)%63:06b}{j%2}00101"
        refresh.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (rig.root/"refresh.avi").write_bytes(movie)
    rig.ff("-i","refresh.avi","-c","copy","-packet_size","512","refresh.wmv")
    rig.compare_video("refresh.wmv",12)
    rig.example("seek","refresh.wmv")
    return refresh


def partial_motion(rig, header, picture):
    # Vary the number of intra luma blocks, crossing the threshold
    # for chroma intra coding. Only signal AC prediction with a neighbour.
    partial=[]
    movie=bytearray(header)
    for i,count in enumerate([1,2,3,4,2,3]):
        fields="0101101"+"1010"+"0"*8+"00000"+"0000110"
        for mb in range(80):
            fields+="0"+"010"
            for j in range(4):
                if j<count:
                    fields+="111" if i>=4 else "001101"
                else:
                    fields+="000000"+f"{(mb+j)%4:02b}"
            if count>=2:
                fields+=str(i%2)
            for j in range(6):
                if j<count or (j>=4 and count>=3):
                    fields+="01"+str((mb+j)%2)
                    if i>=4 and j<4:
                        fields+="0000011001"+("000111" if mb==j==0 else "")
                        fields+=f"{(mb+j)%63:06b}{j%2}00101"
        partial.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (rig.root/"partial.avi").write_bytes(movie)
    rig.ff("-i","partial.avi","-c","copy","-packet_size","512","partial.wmv")
    rig.compare_video("partial.wmv",12)
    rig.example("seek","partial.wmv")
    return partial


def motion(rig, header, extra, anchors):
    picture = anchors[-1]
    mixed = mixed_motion(rig, header, picture)
    refresh = refresh_motion(rig, header, extra, picture)
    partial = partial_motion(rig, header, picture)
    return mixed, refresh, partial


def transforms(rig, header, extra, anchors):
    picture = anchors[-1]
    # Frame-level 8x4, 4x8 and 4x4 transforms, including
    # partially coded blocks and both internal edge orientations.
    split_fields=[]
    header[extra:extra+4]=bytes.fromhex("46a9880d")
    movie=bytearray(header)
    # Prefixes indexed by nonempty quadrant masks, in raster order.
    masks={
        4:(
            "01110 01100 00111 01011 01001 011010 "
            "0010 01010 011011 01000 0000 00110 0001 01111 1"
        ),
        7:(
            "1110 000 1000 1111 1010 00100 "
            "10111 1101 00101 1001 11001 0011 11000 10110 01"
        ),
        15:(
            "101 110 0010 010 1000 00000 11100 "
            "011 00001 0011 11101 0001 10011 10010 1111"
        ),
    }
    for kind in (1,2,3):
        for q in (4,7,15):
            fields=f"{q:05b}"+("0" if q<=8 else "")+("1" if q<=12 else "01")
            fields+="00000"+"00001"+f"{kind:02b}"+"110"
            first=True
            for mb in range(80):
                fields+="0"+"010"+"000001"
                if kind==3:
                    pattern=1+mb%15
                    fields+=masks[q].split()[pattern-1]
                    count=pattern.bit_count()
                else:
                    fields+=["0","10","11"][mb%3]
                    count=2 if mb%3==0 else 1
                for k in range(count):
                    fields+="0000011001"
                    if first:
                        fields+=("101" if q<8 else "0001")+"11"
                        first=False
                    fields += (
                        format((mb + k) % (16 if kind == 3 else 32), "06b")
                        + str(mb % 2)
                        + "00101"
                    )
            split_fields.append("00"+fields)
            movie+=chunk(picture)+chunk("001"+fields)
    (rig.root/"split.avi").write_bytes(movie)
    rig.ff("-i","split.avi","-c","copy","-packet_size","512","split.wmv")
    rig.compare_video("split.wmv",18)
    rig.example("seek","split.wmv")
    return split_fields, masks


def splits(rig, header, extra, anchors, masks):
    picture = anchors[-1]
    # Select transform sizes per macroblock and per coded block.
    mb_codes=[
        "11 101110 1011111 00 10110 10101 01 100 10100 "
        "1011110001 101111001 101111011 101111000000 "
        "101111000001 10111100001 101111010",
        "110 0110 0011 0111 1111 1110 000 010 10 0010100 "
        "0010001 001011 001001 00100001 0010101 00100000",
        "110 000 1110 00101 010 011 0011 1111 10 0010000001 "
        "00100001 001001 00100000001 001000001 0010001 00100000000",
    ]
    block_codes=[
        "11 10001 10000 00 10010 10011 01 101",
        "11 1000 1001 011 000 001 101 010",
        "01 100 1011 1010 110 111 000 001",
    ]
    changing=[]
    movie=bytearray(header)
    for rate,q in enumerate((4,7,15)):
        fields=f"{q:05b}"+("0" if q<=8 else "")+("1" if q<=12 else "01")
        fields+="00000"+"00000"+"110"
        first=True
        for mb in range(80):
            code=mb%16
            fields+="0"+"010"+"11"+mb_codes[rate].split()[code]
            for j in range(6):
                choice=code%8
                if j and code<8:
                    choice=(choice+j)%8
                    fields+=block_codes[rate].split()[choice]
                if choice==7:
                    fields+=masks[q].split()[-1]
                    count=4
                elif j and code>=8 and choice:
                    fields+="0"
                    count=2
                else:
                    count=2 if choice in (3,6) else 1
                for k in range(count):
                    fields+="0000011001"
                    if first:
                        fields+=("101" if q<8 else "0001")+"11"
                        first=False
                    fields+=f"{(mb+j+k)%16:06b}{mb%2}00101"
        changing.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (rig.root/"changing.avi").write_bytes(movie)
    rig.ff("-i","changing.avi","-c","copy","-packet_size","512","changing.wmv")
    rig.compare_video("changing.wmv",6)
    rig.example("seek","changing.wmv")
    return changing


def ranges(rig, header, extra, anchors):
    picture = anchors[-1]
    # All four extended ranges, signed literal motion, edge pullback
    # and explicit hybrid prediction in skipped macroblocks.
    header[extra:extra+4]=bytes.fromhex("46a1c00d")
    displacements=[]
    movie=bytearray(header)
    for r, (code, kx, ky) in enumerate(
        [("0", 9, 8), ("10", 10, 9), ("110", 12, 10), ("111", 13, 11)]
    ):
        # Insert MVRANGE after PQINDEX in the last intra fixture.
        movie+=chunk(picture[:15]+code+picture[15:])
        dx,dy=[(51,-38),(-76,43),(320,-180),(-514,269)][r]
        bits="00101001"+code+"1"+"00000"+"0000110"
        vectors={}
        for y in range(8):
            for x in range(10):
                top=vectors.get((x,y-1),(0,0))
                left=vectors.get((x-1,y),(0,0))
                side=vectors.get((x+1 if x<9 else x-1,y-1),(0,0))
                pred=[sorted(t)[1] for t in zip(top,left,side)] if y else left
                pred=tuple(max(-60-64*p,min(64*(limit-p)-4,v))
                           for v,p,limit in zip(pred,(x,y),(10,8)))
                if x==y==0:
                    bits+="0"+"0000100100110"+format(dx%(1<<kx),f"0{kx}b")
                    bits+=format(dy%(1<<ky),f"0{ky}b")
                    pred=(dx,dy)
                else:
                    bits+="1"
                    if (
                        x
                        and y
                        and any(
                            sum(abs(a - b) for a, b in zip(pred, v)) > 32
                            for v in (top, left)
                        )
                    ):
                        bits+=str(r%2)
                        pred=top if r%2 else left
                vectors[x,y]=pred
        movie+=chunk(bits)
        displacements.append("00"+bits[3:])
    (rig.root/"extended.avi").write_bytes(movie)
    rig.ff("-i","extended.avi","-c","copy","-packet_size","512","extended.wmv")
    rig.compare_video("extended.wmv",8)
    rig.example("seek","extended.wmv")
    return displacements

def run(rig):
    """Reuse the same encoded anchors when testing Advanced mode."""
    inputs = profiles(rig)
    reordering(rig, *inputs)
    prediction(rig, *inputs)
    remapped = quantizers(rig, *inputs)
    mixed, refresh, partial = motion(rig, *inputs)
    split, masks = transforms(rig, *inputs)
    changing = splits(rig, *inputs, masks)
    displacements = ranges(rig, *inputs)
    return remapped, mixed, refresh, partial, split, changing, displacements
