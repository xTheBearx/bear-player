"""Advanced profile motion directions, vector counts and refresh."""

from .vc1_units import compare_stream, unit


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


def _direct_pair(i):
    pred = "10010" + "10011" + "00" + "00000" + "0" * 9 + "110"
    for mb in range(80):
        pred += "000" + ("101", "00")[i % 2] + str((i + mb) % 2)
    bits = (
        "101010"
        + "10011"
        + "000"
        + "0"
        + ("1010" + "0" * 8) * 2
        + "0" * 11
        + "110"
    )
    return unit(13, pred) + unit(13, bits)


def _paired_header():
    return "101010" + "10011" + "000" + "0" + "0010" + "0" * 8 + "00000"


def _explicit_pair(i, mode):
    bits = _paired_header() + "0" * 11 + "110"
    for mb in range(80):
        skip = mb % 5 == 2
        bits += ("1" if skip else "000") + ("0" if mode == "backward" else "10")
        if not skip:
            bits += ("101", "00")[(mb + i) % 2] + str(int((mb + i) % 4 >= 2))
    return unit(13, bits)


def _field_motion(i, book, patterns):
    bits = _paired_header() + "0" * 7 + f"{book:02b}" + "00110"
    for mb in range(80):
        mask = (mb + i) % 4
        bits += "00011" + patterns[mask]
        if mask & 2:
            bits += "101" + str(i % 2)
        if mask & 1:
            bits += "00" + str((mb // 3) % 2)
    return unit(13, bits)


def differences(rig, entry, inter_sequence, inter_anchors):
    # Interlaced B pictures with explicit differences or vectors scaled
    # from the subsequent motion-compensated P picture.
    for mode in ("forward", "backward", "direct"):
        stream = inter_sequence + entry
        for i, packet in enumerate(inter_anchors):
            stream += unit(13, packet)
            if mode == "direct":
                stream += _direct_pair(i)
            elif i:
                stream += _explicit_pair(i, mode)
        name = "ibmv-" + mode
        compare_stream(rig, name, stream, 24 if mode == "direct" else 15)
        # Reuse the exact motion stream with the interlaced loop filter.
        # The last eight luma rows fall outside the visible 120 lines.
        filtered = (
            inter_sequence
            + unit(14, "0100110000011000")
            + stream[len(inter_sequence + entry) :]
        )
        name += "-filter"
        compare_stream(rig, name, filtered, 24 if mode == "direct" else 15)
    _motion_tables(rig, entry, inter_sequence, inter_anchors)


def _motion_tables(rig, entry, inter_sequence, inter_anchors):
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
        stream = inter_sequence + unit(14, "0100000000011000")
        for i, packet in enumerate(inter_anchors):
            stream += unit(13, packet)
            if i:
                stream += _field_motion(i, book, patterns)
        name = f"ipair{book}"
        compare_stream(rig, name, stream, 15)
        if book == 0:
            _fast_pair(
                rig,
                name,
                alt=inter_sequence
                + entry
                + stream[len(inter_sequence + entry) :],
            )


def _fast_pair(rig, name, alt):
    (rig.root / "fast-pair.vc1").write_bytes(alt)
    rig.ff(
        "-r",
        "25",
        "-f",
        "vc1",
        "-i",
        "fast-pair.vc1",
        "-c",
        "copy",
        "-packet_size",
        "512",
        "fast-pair.wmv",
    )
    assert rig.example("rgb", "fast-pair.wmv") == rig.example(
        "rgb", name + ".wmv"
    )
    rig.example("seek", "fast-pair.wmv")
