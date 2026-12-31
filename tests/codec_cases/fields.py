"""VC-1 field order, motion and residual regression vectors."""

from .vc1_motion import intra_coefficients
from .vc1_units import compare_both, compare_stream, entry_point, unit
from .field_maps import sequence, field_body, field_residual


def parity(rig):
    # Independently quantized fields, alternating order and partial rows.
    fields=sequence()+entry_point()
    for i in range(8):
        fields+=unit(13,"11000"+str(i%2)+"010"+field_body(2*i))
        fields+=unit(12,field_body(2*i+1))
        if i:
            fields+=unit(13,"11111"+str(i%2)+"010000"+field_body(2*i+3))
            fields+=unit(12,field_body(2*i+4))
    compare_both(rig, "fields", fields, 15)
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


def _parity_codes(case, i, j):
    alt = ["10", "00", "11", "11", "00", "01", "1", "10"][i]
    dx = ["1100", "011", "0100", "000", "0101", "1101", "001", "11"][i]
    body = "".join(
        ("001" + alt if (mb + i + j) % 3 == 0 else "1")
        if case < 2
        else ("001" + dx + str((i + j + mb // 5) % 2))
        for mb in range(40)
    )
    if case >= 4:
        body = "".join(
            "001" + (alt if mb % 3 == 1 else dx + str((mb + i) % 2))
            for mb in range(40)
        )
    return body


def parity_predictors(rig):
    # Two-reference P fields with the dominant and alternate predictor.
    for case in range(8):
        distance = ["00", "01", "10", "110"][case % 4]
        stream = sequence() + unit(14, "0101010000011000")
        order = str(case % 2) + "010"
        stream += unit(13, "11000" + order + distance + field_body(1)) + unit(
            12, field_body(2)
        )
        for i in range(8):
            for j in range(2):
                prefix = "11011" + order + distance if j == 0 else ""
                head = "1001111" + f"000{i:03b}000110"
                body = _parity_codes(case, i, j)
                stream += unit(13 - j, prefix + head + body)
        name = f"tworef-{case}"
        compare_stream(rig, name, stream, 9)
    previous_anchors(rig)


def _previous_pair(case, i, order):
    stream = bytearray()
    kind = [0, 2, 3, 3][i % 4]
    for j in range(2):
        prefix = "11" + f"{kind:03b}" + order if not j else ""
        if kind & (2 >> j):
            body = (
                "100110"
                + str(case // 2)
                + "1"
                + "0" * 8
                + "110"
                + "001101"
                + str(i % 2)
                + "1" * 39
            )
        else:
            body = field_body(2 * i + j)
        stream += unit(13 - j, prefix + body)
    return stream


def previous_anchors(rig):
    # A P first field reads the previous woven anchor. A P second
    # field can refer to that anchor or the newly decoded first field.
    for case in range(4):
        stream = sequence() + entry_point()
        order = str(case % 2) + "010"
        for i in range(8):
            stream += _previous_pair(case, i, order)
        name = f"ppair-{case}"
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


def _residual_body(variant, i):
    quant = "01001" if variant % 4 < 2 else "10011"
    head = quant + "001" + f"{i:03b}{i % 4:02b}000110"
    mode = ["001", "01", "0", "1011", "011", "10", "0001", "101"][i]
    delta = [["101", "111", "010", "1101"], ["00", "110", "10", "011"]][
        variant % 2
    ][i % 4]
    body = "".join(mode + delta + str((mb // 5 + i) % 2) for mb in range(40))
    if variant % 8 >= 4:
        both = ["0001", "0001", "101", "100", "00", "11", "01", "0"][i]
        body = ""
        for mb in range(40):
            motion = delta + str((mb // 5 + i) % 2)
            body += (
                both
                + motion
                + "010010011"
                + "0000011001"
                + ("000111" if mb == 0 else "")
            )
            body += f"{(mb + i) % 64:06b}{(mb + i) % 2}00101"
    return head + body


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
            stream += unit(13, "11001" + str(i % 2) + "010" + field_body(i))
            stream += unit(12, _residual_body(variant, i))
        name = f"pmotion-{variant}"
        compare_stream(rig, name, stream, 8)


def intra_body(case, i):
    mode = ["0000", "0000", "1000", "1010", "010", "010", "0000", "1000"][i]
    plain = ["1", "1", "11", "11", "10", "011", "001", "1001"][i]
    body = (
        "100111" + "00000" + f"{i:03b}" + "0" * 6
        if case >= 4
        else "10011001" + f"{i:03b}" + "0" * 5
    ) + "110"
    first = True
    for mb in range(40):
        if case % 4 >= 2 and mb % 3 == 1:
            body += plain + ("1" if case >= 4 else "")
            continue
        body += mode + str(case % 2) + str(i % 2) + ("1" if case % 2 else "")
        body += intra_coefficients(mb, "000111" if case % 2 else None, first)
        first = False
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
            order = str(i % 2) + f"0{(i // 2) % 2}0"
            if case >= 4:
                stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                    12, field_body(2 * i + 1)
                )
            else:
                stream += unit(13, "11001" + order + field_body(i))
            if case >= 4 and not i:
                continue
            body = intra_body(case, i)
            if case >= 4:
                stream += unit(13, "11100" + order + "000" + body)
            stream += unit(12, body)
        name = f"fieldrefresh{case}"
        compare_stream(rig, name, stream, 8 if case < 4 else 15)
    direct_fields(rig)


def _direct_body(i, j, kind):
    if (kind, j) in ((5, 1), (6, 0)):
        return field_body(i + 5)
    raw = (i + j) % 2
    mode = ["1", "1", "11", "11", "10", "011", "001", "1001"][i]
    mask = "00000" if raw else "0010" + "0" * 4
    body = (
        "100111"
        + mask
        + f"{i:03b}"
        + "0" * 6
        + "110"
        + (mode + ("0" if raw else "") + "10") * 40
    )
    return body


def direct_fields(rig):
    # Direct B/B, B/BI and BI/B fields. Independently code each
    # FORWARDMB map and alternate the field order on every anchor.
    pairs = sequence() + entry_point()
    for i in range(8):
        order = str(i % 2) + "010"
        pairs += unit(13, "11000" + order + field_body(2 * i)) + unit(
            12, field_body(2 * i + 1)
        )
        if i:
            kind = 4 + (i - 1) % 3
            head = "11" + f"{kind:03b}" + order + "000"
            for j in range(2):
                body = _direct_body(i, j, kind)
                pairs += unit(13 - j, (head if j == 0 else "") + body)
    compare_stream(rig, "bfields", pairs, 15)


def _intensity_bits(case, i, previous):
    index = i // 2 if previous else i % 4
    top = f"{[20, 44, 0, 32][index]:06b}{(i * 7) % 64:06b}"
    bottom = f"{[32, 0, 40, 16][index]:06b}{(i * 9) % 64:06b}"
    intensity = ("00" + top, "01" + bottom, "1" + top + bottom)[case // 2]
    head = "1001101" if previous else "1001100"
    return head + "0001" + "1" + intensity + "0" * 8 + "110" + "1" * 40


def intensity(rig):
    # Field-specific intensity compensation on current and prior anchors.
    for case in range(6):
        stream = sequence() + entry_point()
        for i in range(8):
            order = str(case % 2) + f"0{(i // 2) % 2}0"
            stream += unit(13, "11001" + order + field_body(i))
            body = _intensity_bits(case, i, previous=False)
            stream += unit(12, body)
        name = f"icfield{case}"
        compare_stream(rig, name, stream, 8)
    for case in range(6):
        stream = sequence() + entry_point()
        for i in range(8):
            order = str(case % 2) + f"0{(i // 2) % 2}0"
            if not i % 2:
                stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
                    12, field_body(2 * i + 1)
                )
                continue
            body = _intensity_bits(case, i, previous=True)
            stream += unit(13, "11011" + order + body)
            stream += unit(12, "10011011" + "0" * 8 + "110" + "1" * 40)
        name = f"icprev{case}"
        compare_stream(rig, name, stream, 8)
    field_escapes(rig)


def _escape_pair(i, order, direction):
    # No B field precedes the first anchor.
    if not i:
        return b""
    stream = bytearray()
    for j in range(2):
        idx = (i + j) % 8
        kind = idx % 4
        prefix = "11100" + order + "000" if j == 0 else ""
        head = "10011100000" + f"{idx:03b}000{idx:03b}1{kind:02b}110"
        stream += unit(
            13 - j,
            prefix + head + field_residual(idx, kind, direction),
        )
    return stream


def field_escapes(rig):
    # Each B field restarts the escape lengths. A second forward field
    # must read the first field after its residual has been added.
    for filtered in (False, True):
        directions = [
            ("direct", "010"),
            ("forward", "1"),
            ("backward", "00"),
            ("interp", "0110"),
        ]
        for label, direction in directions:
            stream = sequence()
            stream += unit(
                14, "0100110001011000" if filtered else "0100010001011000"
            )
            for i in range(9):
                order = str(i % 2) + "010"
                stream += unit(13, "11000" + order + field_body(i)) + unit(
                    12, field_body(i + 1)
                )
                stream += _escape_pair(i, order, direction)
            name = f"bfield-residual-{label}-{filtered}"
            compare_stream(rig, name, stream, 17)


def _mixed_body(i, j, bidir, idx):
    mv = ["011", "110", "011", "100", "1110", "101", "111", "101"][idx]
    zero = ["11", "011", "0101", "1111", "11011", "11101", "110", "0"][idx]
    body = ""
    for mb in range(40):
        moving = mb % 3 != 0
        body += mv if moving else zero
        if bidir:
            body += "1" if j else "00"
        if moving:
            body += ("1100" if bidir else "101") + str((mb // 5 + i) % 2)
    return body


def mixed_unit(i, j, bidir, order):
    idx = (i + j) % 8
    prefix = "11100" + order + "000" if bidir and not j else ""
    mode = ["0100101", "10011000" if bidir else "100110000"][idx % 2]
    head = (
        mode[:5]
        + ("" if bidir else "00")
        + mode[5:]
        + ("00000" if bidir else "")
    )
    head += f"{idx:03b}" + ("0" if bidir else "") + f"00000{idx % 4:02b}110"
    body = _mixed_body(i, j, bidir, idx)
    return unit(13 - j if bidir else 12, prefix + head + body)


def mixed(rig):
    # Mixed-MV field headers select a separate set of MBMODE tables and
    # carry a four-vector pattern selector even for one-vector blocks.
    for bidir in (False, True):
        stream = sequence() + unit(14, "0100000000011000")
        for i in range(8 + int(bidir)):
            order = str(i % 2) + "010"
            stream += unit(
                13, ("11000" if bidir else "11001") + order + field_body(i)
            )
            if bidir:
                stream += unit(12, field_body(i + 1))
            if bidir and not i:
                continue
            for j in range(1 + int(bidir)):
                stream += mixed_unit(i, j, bidir, order)
        name = "mixfield-" + ("b" if bidir else "p")
        compare_stream(rig, name, stream, 17 if bidir else 8)
    mixed_distances(rig)


def _distance_bits(case, direction, i, j):
    idx = (i + j) % 8
    head = ("10011" if i < 5 else "01001") + "100000" + f"000{idx:03b}000110"
    dx = ["1100", "011", "0100", "000", "0101", "1101", "001", "11"][idx]
    if case >= 4:
        dx = ["1111", "1111", "1011", "011", "1101", "1001", "0100", "010"][idx]
    body = ""
    for mb in range(40):
        sign = (mb // 5 + i) % 2
        body += "001" + direction + dx + str(sign)
        if case % 4 == 3:
            body += dx + str(1 - sign)
    return head + body


def mixed_distances(rig):
    # Test separately signaled forward/backward differences and half-
    # versus quarter-pixel prediction with a non-default REFDIST.
    for case, direction in enumerate(("1", "00", "0110", "0111") * 2):
        stream = sequence() + unit(14, "0101000000011000")
        for i in range(9):
            order = str(i % 2) + "010"
            stream += unit(
                13,
                "11000"
                + order
                + ["00", "01", "10", "110"][i % 4]
                + field_body(i),
            )
            stream += unit(12, field_body(i + 1))
            if not i:
                continue
            for j in range(2):
                prefix = "11100" + order + "000" if j == 0 else ""
                bits = _distance_bits(case, direction, i, j)
                stream += unit(13 - j, prefix + bits)
        name = f"bmove-{case}"
        compare_stream(rig, name, stream, 17)
