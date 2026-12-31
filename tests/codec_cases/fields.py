"""VC-1 field order, motion and residual regression vectors."""

from .advanced import compare_stream, entry_point, unit


def sequence():
    """Header shared by the field-order vectors at 160 by 120 pixels."""
    return unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")


def field_residual(i,kind=0,direction=""):
    mbmode=["01","001","1001","0","11","00","1","11"][i]
    plain=["1","1","11","11","10","011","001","1001"][i]
    cbp=["010010011","001001","101001","0011","01101","1101","011","111"][i]
    body=""
    for mb in range(40):
        if mb%4==3:
            body+=plain+direction
            continue
        body+=mbmode+direction+cbp
        if kind:
            body+="1111" if kind==3 else "0"
        for sub in range([1,2,2,4][kind]):
            body+="0000011001"+("000111" if mb==sub==0 else "")
            body+=f"{(mb+i+sub)%[64,32,32,16][kind]:06b}{(mb+i+sub)%2}00101"
    return body


def field_body(i):
    q=5+i%10
    body=f"{q:05b}"+("0" if q<=8 else "")+"0010"+"0"*4+"11110"
    for mb in range(40):
        body+="011100" if mb==0 else "00101"
        for j in range(6):
            body+=("1" if j<4 else "00")+"0000011001"
            if mb==j==0:
                body+=("101" if q<8 else "0001")+"11"
            body+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}{3+(mb+j)%12:05b}"
    return body


def parity(rig):
    # Independently quantized fields, alternating order and partial rows.
    fields=sequence()+entry_point()
    for i in range(8):
        fields+=unit(13,"11000"+str(i%2)+"010"+field_body(2*i))
        fields+=unit(12,field_body(2*i+1))
        if i:
            fields+=unit(13,"11111"+str(i%2)+"010000"+field_body(2*i+3))
            fields+=unit(12,field_body(2*i+4))
    compare_stream(rig, "fields", fields, 15, raw=True)
    # I/P field pairs use a half-line parity offset even at zero motion.
    # Cross both field orders and rounding controls with every 1-MV table.
    ip=sequence()+entry_point()
    for i in range(16):
        ip+=unit(13,"11001"+str(i%2)+f"0{(i//2)%2}0"+field_body(i))
        mode=["1","1","11","11","10","011","001","1001"][i%8]
        quant="01001" if i<8 else "10011"
        ip+=unit(12,quant+"001"+f"{i%8:03b}"+"0"*5+"110"+mode*40)
    compare_stream(rig, "ip", ip, 16)
    parity_predictors(rig)


def parity_predictors(rig):
    # Two-reference P fields with the dominant and alternate predictor.
    for case in range(8):
        distance=["00","01","10","110"][case%4]
        stream=sequence()+unit(14,"0101010000011000")
        order=str(case%2)+"010"
        stream += unit(13, "11000" + order + distance + field_body(1)) + unit(
            12, field_body(2)
        )
        for i in range(8):
            for j in range(2):
                prefix="11011"+order+distance if j==0 else ""
                head="1001111"+f"000{i:03b}000110"
                alt=["10","00","11","11","00","01","1","10"][i]
                dx=["1100","011","0100","000","0101","1101","001","11"][i]
                body="".join(
                    ("001"+alt if (mb+i+j)%3==0 else "1") if case<2
                    else ("001"+dx+str((i+j+mb//5)%2)) for mb in range(40)
                )
                if case>=4:
                    body = "".join(
                        "001" + (alt if mb % 3 == 1 else dx + str((mb + i) % 2))
                        for mb in range(40)
                    )
                stream+=unit(13-j,prefix+head+body)
        name=f"tworef-{case}"
        compare_stream(rig, name, stream, 9)
    previous_anchors(rig)


def previous_anchors(rig):
    # A P first field reads the previous woven anchor. A P second
    # field can refer to that anchor or the newly decoded first field.
    for case in range(4):
        stream=sequence()+entry_point()
        order=str(case%2)+"010"
        for i in range(8):
            kind=[0,2,3,3][i%4]
            for j in range(2):
                prefix="11"+f"{kind:03b}"+order if not j else ""
                if kind & (2>>j):
                    body=(
                        "100110"+str(case//2)+"1"+"0"*8
                        +"110"+"001101"+str(i%2)+"1"*39
                    )
                else:
                    body=field_body(2*i+j)
                stream+=unit(13-j,prefix+body)
        name=f"ppair-{case}"
        compare_stream(rig, name, stream, 8)


def residual(rig):
    # MBMODE 4 in the second field. Cycle all eight mode and CBP
    # tables and mix uncoded predictions with coded luma blocks.
    for filtered in (False,True):
        for kind in range(4):
            stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")
            stream += unit(
                14, "0100110001011000" if filtered else "0100010001011000"
            )
            for i in range(8):
                stream+=unit(13,"11001"+str(i%2)+"010"+field_body(i))
                header="10011001"+f"{i:03b}00{i:03b}1{kind:02b}110"
                stream+=unit(12,header+field_residual(i,kind))
            name=f"pfield-residual-{kind}-{filtered}"
            compare_stream(rig, name, stream, 8)
    residual_motion(rig)


def residual_motion(rig):
    # Accumulate signed motion along each axis. Exercise both precisions,
    # FASTUVMC after the field offset, and moving blocks with residuals.
    for variant in range(16):
        stream = sequence() + unit(
            14,
            "0100"
            + str(int(variant % 8 >= 4))
            + str(variant // 8)
            + "0000011000",
        )
        for i in range(8):
            stream+=unit(13,"11001"+str(i%2)+"010"+field_body(i))
            quant="01001" if variant%4<2 else "10011"
            head=quant+"001"+f"{i:03b}{i%4:02b}000110"
            mode=["001","01","0","1011","011","10","0001","101"][i]
            delta = [["101", "111", "010", "1101"], ["00", "110", "10", "011"]][
                variant % 2
            ][i % 4]
            body="".join(mode+delta+str((mb//5+i)%2) for mb in range(40))
            if variant%8>=4:
                both=["0001","0001","101","100","00","11","01","0"][i]
                body=""
                for mb in range(40):
                    motion=delta+str((mb//5+i)%2)
                    body += (
                        both
                        + motion
                        + "010010011"
                        + "0000011001"
                        + ("000111" if mb == 0 else "")
                    )
                    body+=f"{(mb+i)%64:06b}{(mb+i)%2}00101"
            stream+=unit(12,head+body)
        name=f"pmotion-{variant}"
        compare_stream(rig, name, stream, 8)


def intra_body(case, i):
    mode=["0000","0000","1000","1010","010","010","0000","1000"][i]
    plain=["1","1","11","11","10","011","001","1001"][i]
    body=("100111"+"00000"+f"{i:03b}"+"0"*6 if case>=4
          else "10011001"+f"{i:03b}"+"0"*5)+"110"
    first=True
    for mb in range(40):
        if case%4>=2 and mb%3==1:
            body+=plain+("1" if case>=4 else "")
            continue
        body+=mode+str(case%2)+str(i%2)+("1" if case%2 else "")
        for j in range(6):
            body+=("01"+str((mb+j)%2)) if j%2 else ("1" if j<4 else "00")
            if case%2:
                body += (
                    "0000011001"
                    + ("000111" if first else "")
                    + f"{(mb + j) % 63:06b}{j % 2}00101"
                )
                first=False
    return body


def intra(rig):
    # Intra macroblocks in separately coded P and B fields. Cycle the
    # eight 1-MV tables, alternate AC prediction and omit raw direction
    # flags on intra macroblocks even with a raw FORWARDMB plane.
    for case in range(8):
        stream = sequence() + (
            unit(14, "0100110000011000") if case % 4 >= 2 else entry_point()
        )
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            if case>=4:
                stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                    12, field_body(2 * i + 1)
                )
                if not i:
                    continue
            else:
                stream+=unit(13,"11001"+order+field_body(i))
            body = intra_body(case, i)
            if case>=4:
                stream+=unit(13,"11100"+order+"000"+body)
            stream+=unit(12,body)
        name=f"fieldrefresh{case}"
        compare_stream(rig, name, stream, 8 if case<4 else 15)
    direct_fields(rig)


def direct_fields(rig):
    # Direct B/B, B/BI and BI/B fields. Independently code each
    # FORWARDMB map and alternate the field order on every anchor.
    pairs=sequence()+entry_point()
    for i in range(8):
        order=str(i%2)+"010"
        pairs+=unit(13,"11000"+order+field_body(2*i))+unit(12,field_body(2*i+1))
        if i:
            kind=4+(i-1)%3
            head="11"+f"{kind:03b}"+order+"000"
            for j in range(2):
                raw=(i+j)%2
                mode=["1","1","11","11","10","011","001","1001"][i]
                mask="00000" if raw else "0010"+"0"*4
                body = (
                    "100111"
                    + mask
                    + f"{i:03b}"
                    + "0" * 6
                    + "110"
                    + (mode + ("0" if raw else "") + "10") * 40
                )
                if (kind,j) in ((5,1),(6,0)):
                    body=field_body(i+5)
                pairs+=unit(13-j,(head if j==0 else "")+body)
    compare_stream(rig, "bfields", pairs, 15)


def maps(rig):
    # Explicit B directions with no residual or differential motion.
    for label, direction in [
        ("forward", "1"),
        ("backward", "00"),
        ("interp", "0110"),
        ("mixed", ""),
    ]:
        stream=sequence()+entry_point()
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                12, field_body(2 * i + 1)
            )
            if i:
                quant="10011" if i<4 else "01001"
                modes = (
                    ("1" + direction) * 40
                    if direction
                    else ("11" + "100" + "10110" + "100") * 10
                )
                body=quant+"1"+"00000"+"0"*9+"110"+modes
                stream+=unit(13,"11100"+order+"000"+body)+unit(12,body)
        name="bfields-"+label
        compare_stream(rig, name, stream, 15)
    direct_maps(rig)
    reference_maps(rig)


def direct_maps(rig):
    # Irregular direct maps exercise dominant field selection, including
    # opposite-parity ties and the rightmost predictor fallback.
    for case in range(8):
        stream=sequence()+entry_point()
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                12, field_body(2 * i + 1)
            )
            if not i:
                continue
            for j in range(2):
                body="100111"+"00000"+"0"*9+"110"
                for mb in range(40):
                    direct=((mb*31+i*43+j*997+case*13)**3%97)<(case+1)*10
                    mode=case%4 if case%4!=3 else (mb+i+j)%3
                    body+="1"+("010" if direct else ("1","00","0110")[mode])
                stream+=unit(13-j,("11100"+order+"000" if not j else "")+body)
        name=f"mixedb{case}"
        compare_stream(rig, name, stream, 15)


def reference_maps(rig):
    # Tables 132–139. Alternate the selected reference parity and
    # keep independent forward/backward prediction histories.
    altbooks=[
        ["11010","0110"],["11101","1000"],["00010","10101"],["10110","1001"],
        ["111001","0110"],["0010","11111"],["01110","0000"],["0010","0001"]
    ]
    diffbooks=[
        ["1100","1111"],["011","1111"],["0100","1011"],["000","011"],
        ["0101","1101"],["1101","1001"],["001","0100"],["11","010"]
    ]
    for variant in range(16):
        case=variant%8
        stream=sequence()+unit(14,"0100000000011000")
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                12, field_body(2 * i + 1)
            )
            if not i:
                continue
            for j in range(2):
                book=(i+j)%8
                body="100111"+"00000"+"000"+f"{book:03b}"+"000"+"110"
                for mb in range(40):
                    mode=case%4 if case%4!=3 else (mb+i+j)%3
                    body+="001"+("1","00","0111")[mode]
                    for d in range(2 if mode==2 else 1):
                        axis=(case//4+d)%2
                        codes = (
                            altbooks
                            if variant >= 8 and mb % 7 == 0
                            else diffbooks
                        )
                        body+=codes[book][axis]+str((mb+i+j+d)%2)
                stream+=unit(13-j,("11100"+order+"000" if not j else "")+body)
        name=f"bmov{variant}"
        compare_stream(rig, name, stream, 15)


def anchors(rig):
    # P/I, P/P and I/P anchors in both orders. Vary the temporal
    # fraction, vector precision and reference parity.
    for variant in range(16):
        case=variant%8
        precision="01" if variant>=8 else "1"
        stream=sequence()+unit(14,"0100000000011000")
        order=str(case%2)+"010"
        for i in range(8):
            kind=[0,2,3,1][i%4]
            for j in range(2):
                prefix="11"+f"{kind:03b}"+order if not j else ""
                if kind & (2>>j):
                    same=case//2%2 if kind!=1 else 0
                    body="100110"+str(same)+precision+"0"*8+"110"
                    for mb in range(40):
                        body+="001"+("101" if case<4 else "00")+str((i+j+mb)%2)
                else:
                    body=field_body(2*i+j)
                stream+=unit(13-j,prefix+body)
            if i:
                body="10011"+precision+"00000"+"0"*9+"110"+"1010"*40
                stream+=unit(13,"11100"+order+f"{i%7:03b}"+body)+unit(12,body)
        name=f"bdirect{variant}"
        compare_stream(rig, name, stream, 15)
    four_vector_anchors(rig)
    four_vector_b(rig)


def four_vector_anchors(rig):
    # Four-vector fields and adjacent one-vector blocks at the right edge.
    for case in range(8):
        stream=sequence()+unit(14,"0100000000011000")
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream+=unit(13,"11001"+order+field_body(i))
            body="1001100"+"0000"+"0"*10+"110"
            for mb in range(40):
                if case>=4 and (mb+i)%3==1:
                    body+="011101"+str(mb%2)
                    continue
                body+="0100110"
                for j in range(4):
                    axis=case%2 if case%4<2 else (j+i+case)%2
                    body+=("101","00")[axis]+str((j+mb+i)%2)
            stream+=unit(12,body)
        name=f"fourfield{case}"
        compare_stream(rig, name, stream, 8)


def four_vector_b(rig):
    for case in range(8):
        stream=sequence()+unit(14,"0100000000011000")
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                12, field_body(2 * i + 1)
            )
            if not i:
                continue
            for j in range(2):
                body="10011"+"000"+"00000"+"0"*11+"110"
                for mb in range(40):
                    direction=str(case%2 if case<4 else (mb+i+j)%2)
                    four=case<6 or (mb+i)%3!=1
                    if four:
                        body+="01001"+direction+"10"
                    else:
                        body+="011"+direction+("" if direction=="1" else "0")
                    for d in range(4 if four else 1):
                        axis=case//2 if case<4 else (i+j+d+case)%2
                        body+=("1100","1111")[axis]+str((mb+i+j+d)%2)
                stream+=unit(13-j,("11100"+order+"000" if not j else "")+body)
        name=f"bfour{case}"
        compare_stream(rig, name, stream, 15)


def intensity(rig):
    # Field-specific intensity compensation on current and prior anchors.
    for case in range(6):
        stream=sequence()+entry_point()
        for i in range(8):
            order=str(case%2)+f"0{(i//2)%2}0"
            stream+=unit(13,"11001"+order+field_body(i))
            top=f"{[20,44,0,32][i%4]:06b}{(i*7)%64:06b}"
            bottom=f"{[32,0,40,16][i%4]:06b}{(i*9)%64:06b}"
            intensity=("00"+top,"01"+bottom,"1"+top+bottom)[case//2]
            body="1001100"+"0001"+"1"+intensity+"0"*8+"110"+"1"*40
            stream+=unit(12,body)
        name=f"icfield{case}"
        compare_stream(rig, name, stream, 8)
    for case in range(6):
        stream=sequence()+entry_point()
        for i in range(8):
            order=str(case%2)+f"0{(i//2)%2}0"
            if not i%2:
                stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                    12, field_body(2 * i + 1)
                )
                continue
            top=f"{[20,44,0,32][i//2]:06b}{(i*7)%64:06b}"
            bottom=f"{[32,0,40,16][i//2]:06b}{(i*9)%64:06b}"
            intensity=("00"+top,"01"+bottom,"1"+top+bottom)[case//2]
            body="1001101"+"0001"+"1"+intensity+"0"*8+"110"+"1"*40
            stream+=unit(13,"11011"+order+body)
            stream+=unit(12,"10011011"+"0"*8+"110"+"1"*40)
        name=f"icprev{case}"
        compare_stream(rig, name, stream, 8)
    field_escapes(rig)


def field_escapes(rig):
    # Each B field restarts the escape lengths. A second forward field
    # must read the first field after its residual has been added.
    for filtered in (False,True):
        directions = [
            ("direct", "010"),
            ("forward", "1"),
            ("backward", "00"),
            ("interp", "0110"),
        ]
        for label,direction in directions:
            stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")
            stream += unit(
                14, "0100110001011000" if filtered else "0100010001011000"
            )
            for i in range(9):
                order=str(i%2)+"010"
                stream += unit(13, "11000" + order + field_body(i)) + unit(
                    12, field_body(i + 1)
                )
                if i:
                    for j in range(2):
                        idx=(i+j)%8
                        kind=idx%4
                        prefix="11100"+order+"000" if j==0 else ""
                        head = (
                            "10011100000"
                            + f"{idx:03b}000{idx:03b}1{kind:02b}110"
                        )
                        stream += unit(
                            13 - j,
                            prefix
                            + head
                            + field_residual(idx, kind, direction),
                        )
            name=f"bfield-residual-{label}-{filtered}"
            compare_stream(rig, name, stream, 17)


def mixed_unit(i, j, bidir, order):
    idx=(i+j)%8
    prefix="11100"+order+"000" if bidir and not j else ""
    mode=["0100101","10011000" if bidir else "100110000"][idx%2]
    head=mode[:5]+("" if bidir else "00")+mode[5:]+("00000" if bidir else "")
    head+=f"{idx:03b}"+("0" if bidir else "")+f"00000{idx%4:02b}110"
    mv=["011","110","011","100","1110","101","111","101"][idx]
    zero=["11","011","0101","1111","11011","11101","110","0"][idx]
    body=""
    for mb in range(40):
        moving=mb%3!=0
        body+=mv if moving else zero
        if bidir:
            body+="1" if j else "00"
        if moving:
            body+=("1100" if bidir else "101")+str((mb//5+i)%2)
    return unit(13-j if bidir else 12,prefix+head+body)


def mixed(rig):
    # Mixed-MV field headers select a separate set of MBMODE tables and
    # carry a four-vector pattern selector even for one-vector blocks.
    for bidir in (False,True):
        stream=sequence()+unit(14,"0100000000011000")
        for i in range(8+int(bidir)):
            order=str(i%2)+"010"
            stream+=unit(13,("11000" if bidir else "11001")+order+field_body(i))
            if bidir:
                stream+=unit(12,field_body(i+1))
                if not i:
                    continue
            for j in range(1+int(bidir)):
                stream += mixed_unit(i, j, bidir, order)
        name="mixfield-"+("b" if bidir else "p")
        compare_stream(rig, name, stream, 17 if bidir else 8)
    mixed_distances(rig)


def mixed_distances(rig):
    # Test separately signaled forward/backward differences and half-
    # versus quarter-pixel prediction with a non-default REFDIST.
    for case,direction in enumerate(("1","00","0110","0111")*2):
        stream=sequence()+unit(14,"0101000000011000")
        for i in range(9):
            order=str(i%2)+"010"
            stream += unit(
                13,
                "11000"
                + order
                + ["00", "01", "10", "110"][i % 4]
                + field_body(i),
            )
            stream+=unit(12,field_body(i+1))
            if not i:
                continue
            for j in range(2):
                idx=(i+j)%8
                prefix="11100"+order+"000" if j==0 else ""
                head = (
                    ("10011" if i < 5 else "01001")
                    + "100000"
                    + f"000{idx:03b}000110"
                )
                dx=["1100","011","0100","000","0101","1101","001","11"][idx]
                if case>=4:
                    dx=[
                        "1111","1111","1011","011",
                        "1101","1001","0100","010"
                    ][idx]
                body=""
                for mb in range(40):
                    sign=(mb//5+i)%2
                    body+="001"+direction+dx+str(sign)
                    if case%4==3:
                        body+=dx+str(1-sign)
                stream+=unit(13-j,prefix+head+body)
        name=f"bmove-{case}"
        compare_stream(rig, name, stream, 17)
