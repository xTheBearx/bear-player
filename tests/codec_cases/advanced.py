"""VC-1 Advanced progressive and interlaced picture comparisons."""

from .vc1 import predicted


def unit(kind,bits):
    bits+="1"
    payload = int(bits.ljust((len(bits) + 7) // 8 * 8, "0"), 2).to_bytes(
        (len(bits) + 7) // 8, "big"
    )
    out=bytearray([0,0,1,kind])
    for byte in payload:
        if out[-2:]==bytes(2) and byte<4:
            out.append(3)
        out.append(byte)
    return out


def entry_point():
    return unit(14,"0100010000011000")


def compare_stream(rig, name, stream, count, *, raw=False):
    """Remux an advanced profile vector and exercise decoding and seeking."""
    (rig.root/(name+".vc1")).write_bytes(stream)
    rig.ff("-r","25","-f","vc1",
       "-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
    rig.compare_video(name+".wmv", count)
    if raw:
        rig.compare_video(name+".vc1", count)
    rig.example("seek",name+".wmv")


def progressive(rig):
    previous_frame = ""

    # Advanced profile sequence, entry point and progressive pictures.
    # Start code emulation prevention applies independently to each unit.
    sequence=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"00001000")
    entry=entry_point()
    progressive = (
        unit(15, "1101001011010100" + f"{79:012b}{59:012b}" + "01001000")
        + entry
    )
    interlaced=bytearray(progressive)
    movie=sequence+entry
    advanced_anchors=[]
    overlap=sequence+unit(14,"0100110000111000")
    for i,q in enumerate([3,6,8,9,12,19,5,11]):
        # 10x8 macroblocks leave a residual column after twelve 3x2 tiles.
        plane=["00000","0010"+"0"*8,"0011"+"0"*10,"010"+"0"*40,
               "011"+"1"*12+"0","00001"+"1"*12+"0",
               "0001"+"100"+"0"*39,"111"+"000111"*12+"1"+"1"*8][i]
        header_bits="1101"+f"{q:05b}"+("0" if q<=8 else "")+plane
        # Disabled, unconditional, RAW and row-coded selective overlap.
        cond={3:"0",6:"10",8:"1100000",5:"110010"+"0"*8}.get(q,"")
        fieldtx=["00000","0010"+"0"*8,"1010"+"0"*8][i%3]
        frame="101101"+str(i%2)+header_bits[4:-len(plane)]+fieldtx+plane+"11110"
        picture=header_bits+"11110"
        both=header_bits+cond+"11110"
        for mb in range(80):
            flags=("011100" if mb==0 else "00101")+("0" if i==0 else "")
            coefficients=""
            for j in range(6):
                coefficients+=("1" if j<4 else "00")+"0000011001"
                if mb==j==0:
                    coefficients+=("101" if q<8 else "0001")+"11"
                coefficients+=(
                    f"{(mb+5*j+i)%63:06b}"
                    f"{(mb+i+j)%2}{3+(mb+j)%12:05b}"
                )
            frame+=(str((mb+mb//10)%2) if i%3==0 else "")+flags+coefficients
            picture+=flags+coefficients
            both+=flags+(str(int(mb%3!=0)) if q==8 else "")+coefficients
        interlaced+=unit(13,frame)
        if i:
            interlaced+=unit(13,"101110"+previous_frame[5:])
        previous_frame=frame
        advanced_anchors.append(picture)
        overlap+=unit(13,both)
        # FCM=0, UVSAMP after rounding control except on skipped frames.
        progressive+=unit(13,"0"+picture[:4]+str(i%2)+picture[4:])
        for packet in predicted("00",i):
            progressive+=unit(13,"0"+packet[:2]+str(i%2)+packet[2:])
        progressive+=unit(13,"01111")
        movie+=unit(13,picture)
        for packet in predicted("00",i):
            movie+=unit(13,packet)
        movie+=unit(13,"1111")
        movie+=unit(13,"010011001"+"1010"+"0"*8+"0000110")
    for case,mode in enumerate(("11","010","0110","0111","BI")):
        stream=sequence+entry
        for i,anchor in enumerate(advanced_anchors):
            stream+=unit(13,anchor)
            if i:
                stream+=unit(13,"1110"+anchor[3:] if mode=="BI" else
                             "101000"+"001100"+"0"+"00000"*2+"0000110"+mode*80)
        name=f"bidirectional-advanced-{case}"
        compare_stream(rig, name, stream, 15)
    return sequence, entry, picture, movie, overlap, progressive, interlaced


def interlaced(rig, entry):
    # FCM=10. Alternate raw transform flags with compressed all-frame
    # and all-field planes. Mix prediction and both kinds of filtering.
    inter_sequence=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"01001000")
    inter_anchors=[]
    for name, entry_bits in [
        ("fieldtx", "0100010000011000"),
        ("field-filter", "0100110000011000"),
        ("field-overlap", "0100010000111000"),
        ("field-both", "0100110000111000"),
    ]:
        stream=inter_sequence+unit(14,entry_bits)
        for i in range(8):
            raw=i%2==0
            field_bits="00000" if raw else ("1010" if i%4==1 else "0010")+"0"*8
            packet="1011010"+"10011"+field_bits+"00000"+"11110"
            for mb in range(80):
                packet+=(str((mb+i//2)%2) if raw else "")
                packet+=("011100" if mb==0 else "00101")+str(int(mb%3!=0))
                for j in range(6):
                    packet += (
                        "01" + str(mb % 2)
                        if j % 2 == 0
                        else ("1" if j < 4 else "00")
                    ) + "0000011001"
                    if mb==j==0:
                        packet+="000111"
                    packet+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}00101"
            if name=="fieldtx":
                inter_anchors.append(packet)
            stream+=unit(13,packet)
        compare_stream(rig, name, stream, 8)
    skipped(rig, entry, inter_sequence, inter_anchors)
    borders(rig, entry, inter_sequence, inter_anchors)
    return inter_sequence, inter_anchors


def skipped(rig, entry, inter_sequence, inter_anchors):
    # A B picture still carries motion direction flags when all blocks
    # skip the residual. Check raw and compressed skip planes.
    for mode in ("P","L","D","F","B","M"):
        stream=inter_sequence+entry
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            raw=i%2==0
            skip="00000" if raw else "1010"+"0"*8
            if mode in ("P","L"):
                light="1"+f"{i*8:06b}{(i*15)%64:06b}" if mode=="L" else "0"
                stream+=unit(
                    13,"10010"+"10011"+"0"+light
                    +skip+"0"*9+"110"+("1"*80 if raw else "")
                )
            elif i:
                direct=("1010" if mode=="D" else "0010")+"0"*8
                mv={"D":"","F":"0","B":"10","M":"11"}[mode]
                bits="101010"+"10011"+"000"+"0"+direct+skip+"0"*11+"110"
                stream+=unit(13,bits+(("1" if raw else "")+mv)*80)
        name="iskip"+mode
        compare_stream(rig, name, stream, 16 if mode in ("P","L") else 15)


def borders(rig, entry, inter_sequence, inter_anchors):
    # Interlaced frame P motion with alternating horizontal and vertical
    # quarter-sample differences, including the top and bottom borders.
    for book in range(4):
        stream=inter_sequence+entry
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            bits=(
                "100"+str(i%2)+"0"+"10011"+"00"+"00000"
                +f"{book:02b}"*2+"00000"+"110"
            )
            for mb in range(80):
                if (i<2 and mb) or (i>=4 and mb%4==0):
                    bits+="1"
                else:
                    bits+="0"+("00","000101","1010","1")[book]
                    axis=(i+mb)%2
                    codes=(("101","111","010","1101"),("00","110","10","011"))
                    bits+=codes[axis][book]+str(int((mb+i)%4>=2))
            stream+=unit(13,bits)
        name=f"imv{book}"
        compare_stream(rig, name, stream, 16)


def differences(rig, entry, inter_sequence, inter_anchors):
    # Interlaced B pictures with explicit differences or vectors scaled
    # from the subsequent motion-compensated P picture.
    for mode in ("forward","backward","direct"):
        stream=inter_sequence+entry
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            if mode=="direct":
                pred="10010"+"10011"+"00"+"00000"+"0"*9+"110"
                for mb in range(80):
                    pred+="000"+("101","00")[i%2]+str((i+mb)%2)
                stream+=unit(13,pred)
                bits="101010"+"10011"+"000"+"0"+("1010"+"0"*8)*2+"0"*11+"110"
            elif i:
                bits=(
                    "101010"+"10011"+"000"+"0"+"0010"+"0"*8
                    +"00000"+"0"*11+"110"
                )
                for mb in range(80):
                    skip=mb%5==2
                    bits += ("1" if skip else "000") + (
                        "0" if mode == "backward" else "10"
                    )
                    if not skip:
                        bits+=("101","00")[(mb+i)%2]+str(int((mb+i)%4>=2))
            else:
                continue
            stream+=unit(13,bits)
        name="ibmv-"+mode
        compare_stream(rig, name, stream, 24 if mode=="direct" else 15)
        # Reuse the exact motion stream with the interlaced loop filter.
        # The last eight luma rows fall outside the visible 120 lines.
        filtered = (
            inter_sequence
            + unit(14, "0100110000011000")
            + stream[len(inter_sequence + entry) :]
        )
        name+="-filter"
        compare_stream(rig, name, filtered, 24 if mode=="direct" else 15)
    # All four 2MVBP tables. Section 10.7.3.7 ignores FASTUVMC
    # for interlaced frame motion, including the second prediction.
    for book, patterns in enumerate(
        [
            ("10", "01", "00", "11"),
            ("1", "00", "010", "011"),
            ("010", "00", "011", "1"),
            ("1", "011", "010", "00"),
        ]
    ):
        stream=inter_sequence+unit(14,"0100000000011000")
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            if i:
                bits=(
                    "101010"+"10011"+"000"+"0"+"0010"+"0"*8
                    +"00000"+"0"*7+f"{book:02b}"+"00110"
                )
                for mb in range(80):
                    mask=(mb+i)%4
                    bits+="00011"+patterns[mask]
                    if mask&2:
                        bits+="101"+str(i%2)
                    if mask&1:
                        bits+="00"+str((mb//3)%2)
                stream+=unit(13,bits)
        name=f"ipair{book}"
        compare_stream(rig, name, stream, 15)
        if book==0:
            alt=inter_sequence+entry+stream[len(inter_sequence+entry):]
            (rig.root/"fast-pair.vc1").write_bytes(alt)
            rig.ff("-r","25","-f","vc1","-i","fast-pair.vc1",
                   "-c","copy","-packet_size","512","fast-pair.wmv")
            assert rig.example("rgb", "fast-pair.wmv") == rig.example(
                "rgb", name + ".wmv"
            )
            rig.example("seek","fast-pair.wmv")


def residual(rig, entry, inter_sequence, inter_anchors):
    # All eight interlaced CBPCY tables, frame and field residuals.
    for case, code in enumerate(
        ["010010011", "001001", "101001", "0011", "01101", "1101", "011", "111"]
    ):
        stream=inter_sequence+entry
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            bits="10010"+"10011"+"00"+"00000"+"0000"+f"{case:03b}"+"00"+"110"
            for mb in range(80):
                bits+="0"+("10001" if i%2==0 else "10000")+code
                bits+="0000011001"+("000111" if mb==0 else "")
                bits+=f"{(mb+i)%64:06b}{(mb+i)%2}00101"
            stream+=unit(13,bits)
        name=f"ires{case}"
        compare_stream(rig, name, stream, 16)
    split_residual(rig, inter_sequence, inter_anchors)
    direct_residual(rig, entry, inter_sequence, inter_anchors)


def split_residual(rig, inter_sequence, inter_anchors):
    # Split transforms and direct B prediction with frame and field corrections.
    for filtered in (False,True):
        for kind in (1,2,3):
            stream = inter_sequence + unit(
                14, "0100110001011000" if filtered else "0100010001011000"
            )
            for i,packet in enumerate(inter_anchors):
                stream+=unit(13,packet)
                bits="10010"+"10011"+"00"+"00000"+"0"*9+"1"+f"{kind:02b}"+"110"
                for mb in range(80):
                    bits+="0"+("10001" if i%2==0 else "10000")+"010010011"
                    bits+="1111" if kind==3 else "0"
                    for sub in range(4 if kind==3 else 2):
                        bits+="0000011001"+("000111" if mb==sub==0 else "")
                        bits+=(
                            f"{(mb+i+sub)%(16 if kind==3 else 32):06b}"
                            f"{(mb+i+sub)%2}00101"
                        )
                stream+=unit(13,bits)
            name=f"isplit{kind}-{filtered}"
            compare_stream(rig, name, stream, 16)


def direct_residual(rig, entry, inter_sequence, inter_anchors):
    stream=inter_sequence+entry
    for i,packet in enumerate(inter_anchors):
        stream+=unit(13,packet)
        if not i:
            continue
        bits="101010"+"10011"+"000"+"0"+"1010"+"0"*8+"00000"+"0"*11+"110"
        for mb in range(80):
            bits+="0"+("10001" if i%2==0 else "10000")+"010010011"
            bits+="0000011001"+("000111" if mb==0 else "")
            bits+=f"{(mb+i)%64:06b}{(mb+i)%2}00101"
        stream+=unit(13,bits)
    (rig.root/"ibres.vc1").write_bytes(stream)
    compare_stream(rig, "ibres", stream, 15)


def directions(rig, inter_sequence, inter_anchors):
    # Independent top and bottom vectors, then mixed frame, skipped
    # and field motion. A direct B frame references each P anchor.
    for variant in range(8):
        case=variant%4
        stream=inter_sequence+unit(14,"0100000000011000")
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            bits="10010"+"10011"+"00"+"00000"+"0"*9+"110"
            for mb in range(80):
                if case>=2 and (mb+i)%4==2:
                    bits+="000101"+str(mb%2)
                    continue
                if case>=2 and (mb+i)%4==1:
                    bits+="1"
                    continue
                bits+="01111"
                for field in range(2):
                    axis=case%2 if case<2 else (field+i)%2
                    sign=field if case<2 else (mb+i+field)%2
                    bits+=("101","00")[axis]+str(sign)
            stream+=unit(13,bits)
            if variant>=4:
                stream+=unit(13,"101010"+"10011"+"000"+"0"+"1010"
                     +"0"*8+"00000"+"0"*11+"110"
                            +"011"*80)
            else:
                stream+=unit(
                    13,"101010"+"10011"+"000"+"0"
                    +("1010"+"0"*8)*2+"0"*11+"110"
                )
        name=f"mixedtwo{variant}"
        compare_stream(rig, name, stream, 24)
    switched_directions(rig, inter_sequence, inter_anchors)
    four_vectors(rig, inter_sequence, inter_anchors)


def switched_directions(rig, inter_sequence, inter_anchors):
    # Forward, backward, switched fields, interpolated and direct.
    for case in range(5):
        stream=inter_sequence+unit(14,"0100000000011000")
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            if not i:
                continue
            direct=("1010" if case==4 else "0010")+"0"*8
            bits="101010"+"10011"+"000"+"0"+direct+"00000"+"0"*11+"110"
            for mb in range(80):
                bits+="011"
                if case==4:
                    continue
                bits+=("10011","0011","10111","1110")[case]
                for j in range(4 if case==3 else 2):
                    bits+=("101","00")[(i+j)%2]+str((mb+j)%2)
            stream+=unit(13,bits)
        name=f"btwo{case}"
        compare_stream(rig, name, stream, 15)


def four_vectors(rig, inter_sequence, inter_anchors):
    # Four frame or field vectors, mixed neighbors and two-field direct B.
    for case in range(8):
        stream=inter_sequence+unit(14,"0100000000011000")
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            bits="10010"+"10011"+"10"+"00000"+"0"*11+"110"
            for mb in range(80):
                kind=case%2 if case<4 else (mb+i)% (2 if case<6 else 4)
                if kind==3:
                    bits+="1"
                    continue
                bits+=("01000010010","0101110110","01111")[kind]
                for j in range(2 if kind==2 else 4):
                    axis=case//2 if case<4 else (j+i+case)%2
                    bits+=("101","00")[axis]+str((j+mb+i)%2)
            stream+=unit(13,bits)
            stream+=unit(13,"101010"+"10011"+"000"+"0"+"1010"
                 +"0"*8+"00000"+"0"*11+"110"
                            +"011"*80)
        name=f"interquad{case}"
        compare_stream(rig, name, stream, 24)


def refresh(rig, inter_sequence, inter_anchors):
    # Intra refresh in P and B frames, frame and field transforms,
    # with and without neighboring skipped blocks and AC prediction.
    for variant in range(16):
        case=variant%8
        coded=variant<8
        stream = inter_sequence + unit(
            14, "0100100000011000" if case % 2 else "0100000000011000"
        )
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            if case>=4 and not i:
                continue
            if case<4:
                bits="10010"+"10011"+"00"+"00000"+"0"*9+"110"
            else:
                bits=(
                    "101010"+"10011"+"000"+"0"+"0010"+"0"*8
                    +"00000"+"0"*11+"110"
                )
            first=True
            for mb in range(80):
                if case%4>=2 and (mb+i)%3==1:
                    bits+="1"+("0" if case>=4 else "")
                    continue
                bits+="010111"+str(case%2)+("11" if coded else "0")+str(i%2)
                for j in range(6):
                    bits += (
                        ("01" + str((mb + j) % 2))
                        if j % 2
                        else ("1" if j < 4 else "00")
                    )
                    if not coded:
                        continue
                    bits += (
                        "0000011001"
                        + ("000111" if first else "")
                        + f"{(mb + j) % 63:06b}{j % 2}00101"
                    )
                    first=False
            stream+=unit(13,bits)
        name=f"interrefresh{variant}"
        compare_stream(rig, name, stream, 16 if case<4 else 15)


def paired_field_bits(prefix, i, field):
    bits=(prefix if field==0 else "")+"10011"+"00000"+"11110"
    for mb in range(40):
        bits+=("011100" if mb==0 else "00101")+"0"
        for j in range(6):
            bits+=("1" if j<4 else "00")+"0000011001"
            if mb==j==0:
                bits+="000111"
            bits+=f"{(mb+5*j+i+field*19)%63:06b}{(mb+i+j+field)%2}00101"
    return bits


def paired_fields(rig):
    # FCM=11. Distinct top and bottom AC patterns reveal parity swaps.
    # BI pairs are coded after their following reference.
    for name in ("fpair","fbottom","fref","fbi"):
        seq_flags="11001000" if name=="fbottom" else "01001000"
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+seq_flags)
        stream += unit(
            14, "0101110000011000" if name == "fref" else "0100010000011000"
        )
        for i in range(8):
            prefix = {"fbottom": "110000010", "fref": "110001001"}.get(
                name, "1100010"
            )
            if name=="fbi" and i and i%2==0:
                prefix="1111110000"
            for field in range(2):
                bits = paired_field_bits(prefix, i, field)
                stream+=unit(13-field,bits)
        compare_stream(rig, name, stream, 8)


def quantizers(rig, sequence):
    # Signal quantizers after TRANSDCTAB for Advanced intra pictures.
    stream=sequence+unit(14,"0100010010011000")
    for i,dq in enumerate(("100010","10110011","11011001","1111010","1110")):
        quant_picture="1101"+"10011"+"00000"+"11110"+dq
        for mb in range(80):
            quant_picture+=("011100" if mb==0 else "00101")+str(int(mb%3!=0))
            if i==3:
                quant_picture+=str(mb%2)
            if i==4:
                quant_picture+=("000","010","11101010")[mb%3]
            for j in range(6):
                code="01"+str((mb+j)%2) if j%2==0 else ("1" if j<4 else "00")
                quant_picture+=code+"0000011001"
                if mb==j==0:
                    quant_picture+="10111"
                quant_picture+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}00101"
        stream+=unit(13,quant_picture)
    compare_stream(rig, "quant", stream, 5)


def predicted_pairs(rig, streams, predictions):
    sequence, entry, picture, *_ = streams
    remapped, mixed, intra, partial, split, changing, displacements = (
        predictions
    )
    for name, prefix, parts, count in (
        ("light", entry, remapped, 12),
        ("four", unit(14,"0100110000011000"), mixed, 12),
        ("pintra", unit(14,"0100110000111000"), intra, 12),
        ("parts", unit(14,"0100110000111000"), partial, 12),
        ("small", unit(14,"0100110001011000"), split, 18),
        ("adaptive", unit(14,"0100110001011000"), changing, 6),
    ):
        stream=sequence+prefix
        for bits in parts:
            stream+=unit(13,picture)+unit(13,bits)
        compare_stream(rig, name, stream, count)
    extended=sequence+unit(14,"01000110000110000")
    for displacement in displacements:
        extended+=unit(13,picture)+unit(13,displacement)
    compare_stream(rig, "far", extended, 8)


def compare_profiles(rig, streams):
    sequence, entry, _, movie, overlap, fcm, interlace = streams
    compare_stream(rig, "overlap", overlap, 8)
    compare_stream(rig, "advanced", movie, 48)
    filtered = (
        sequence
        + unit(14, "0100110000011000")
        + movie[len(sequence) + len(entry) :]
    )
    compare_stream(rig, "filtered", filtered, 48)
    compare_stream(rig, "fcm", fcm, 40, raw=True)
    compare_stream(rig, "interlace", interlace, 15, raw=True)


def run(rig, predictions):
    streams = progressive(rig)
    entry = streams[1]
    inter = interlaced(rig, entry)
    differences(rig, entry, *inter)
    residual(rig, entry, *inter)
    directions(rig, *inter)
    refresh(rig, *inter)
    paired_fields(rig)
    quantizers(rig, streams[0])
    predicted_pairs(rig, streams, predictions)
    compare_profiles(rig, streams)
