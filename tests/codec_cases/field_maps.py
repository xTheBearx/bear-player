"""VC-1 field headers, reference maps and four-vector anchors."""

from functools import partial

from .vc1_units import compare_stream, entry_point, unit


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


def _mapped_stream(entry, body):
    """Code two B fields per pair after the initial I anchor."""
    stream = sequence() + entry
    for i in range(8):
        order = str(i % 2) + f"0{(i // 2) % 2}0"
        stream += unit(13, "11000" + order + field_body(2 * i)) + unit(
            12, field_body(2 * i + 1)
        )
        if not i:
            continue
        for j in range(2):
            prefix = "11100" + order + "000" if not j else ""
            stream += unit(13 - j, prefix + body(i, j))
    return stream


def _direct_modes(case, i, j):
    body = "100111" + "00000" + "0" * 9 + "110"
    for mb in range(40):
        direct = ((mb * 31 + i * 43 + j * 997 + case * 13) ** 3 % 97) < (
            case + 1
        ) * 10
        mode = case % 4 if case % 4 != 3 else (mb + i + j) % 3
        body += "1" + ("010" if direct else ("1", "00", "0110")[mode])
    return body


def direct_maps(rig):
    # Irregular direct maps exercise dominant field selection, including
    # opposite-parity ties and the rightmost predictor fallback.
    for case in range(8):
        stream = _mapped_stream(entry_point(), partial(_direct_modes, case))
        name = f"mixedb{case}"
        compare_stream(rig, name, stream, 15)


_ALTERNATE = [
    ["11010","0110"],["11101","1000"],["00010","10101"],["10110","1001"],
    ["111001","0110"],["0010","11111"],["01110","0000"],["0010","0001"]
]
_DIFFERENTIAL = [
    ["1100","1111"],["011","1111"],["0100","1011"],["000","011"],
    ["0101","1101"],["1101","1001"],["001","0100"],["11","010"]
]


def _reference_modes(variant, i, j):
    case = variant % 8
    book = (i + j) % 8
    body = "100111" + "00000" + "000" + f"{book:03b}" + "000" + "110"
    for mb in range(40):
        mode = case % 4 if case % 4 != 3 else (mb + i + j) % 3
        body += "001" + ("1", "00", "0111")[mode]
        for d in range(2 if mode == 2 else 1):
            axis = (case // 4 + d) % 2
            codes = (
                _ALTERNATE if variant >= 8 and mb % 7 == 0 else _DIFFERENTIAL
            )
            body += codes[book][axis] + str((mb + i + j + d) % 2)
    return body


def reference_maps(rig):
    # Tables 132–139. Alternate the selected reference parity and
    # keep independent forward/backward prediction histories.
    for variant in range(16):
        stream = _mapped_stream(
            unit(14, "0100000000011000"), partial(_reference_modes, variant)
        )
        name = f"bmov{variant}"
        compare_stream(rig, name, stream, 15)


def _anchor_pair(variant, i, order):
    case = variant % 8
    precision = "01" if variant >= 8 else "1"
    stream = bytearray()
    kind = [0, 2, 3, 1][i % 4]
    for j in range(2):
        prefix = "11" + f"{kind:03b}" + order if not j else ""
        if kind & (2 >> j):
            same = case // 2 % 2 if kind != 1 else 0
            body = "100110" + str(same) + precision + "0" * 8 + "110"
            for mb in range(40):
                body += (
                    "001"
                    + ("101" if case < 4 else "00")
                    + str((i + j + mb) % 2)
                )
        else:
            body = field_body(2 * i + j)
        stream += unit(13 - j, prefix + body)
    return stream


def anchors(rig):
    # P/I, P/P and I/P anchors in both orders. Vary the temporal
    # fraction, vector precision and reference parity.
    for variant in range(16):
        case = variant % 8
        precision = "01" if variant >= 8 else "1"
        stream = sequence() + unit(14, "0100000000011000")
        order = str(case % 2) + "010"
        for i in range(8):
            stream += _anchor_pair(variant, i, order)
            if i:
                body = (
                    "10011"
                    + precision
                    + "00000"
                    + "0" * 9
                    + "110"
                    + "1010" * 40
                )
                stream += unit(
                    13, "11100" + order + f"{i % 7:03b}" + body
                ) + unit(12, body)
        name = f"bdirect{variant}"
        compare_stream(rig, name, stream, 15)
    four_vector_anchors(rig)
    four_vector_b(rig)


def _four_anchor(case, i):
    body = "1001100" + "0000" + "0" * 10 + "110"
    for mb in range(40):
        if case >= 4 and (mb + i) % 3 == 1:
            body += "011101" + str(mb % 2)
            continue
        body += "0100110"
        for j in range(4):
            axis = case % 2 if case % 4 < 2 else (j + i + case) % 2
            body += ("101", "00")[axis] + str((j + mb + i) % 2)
    return body


def four_vector_anchors(rig):
    # Four-vector fields and adjacent one-vector blocks at the right edge.
    for case in range(8):
        stream = sequence() + unit(14, "0100000000011000")
        for i in range(8):
            order = str(i % 2) + f"0{(i // 2) % 2}0"
            stream += unit(13, "11001" + order + field_body(i))
            stream += unit(12, _four_anchor(case, i))
        name = f"fourfield{case}"
        compare_stream(rig, name, stream, 8)


def _four_modes(case, i, j):
    body = "10011" + "000" + "00000" + "0" * 11 + "110"
    for mb in range(40):
        direction = str(case % 2 if case < 4 else (mb + i + j) % 2)
        four = case < 6 or (mb + i) % 3 != 1
        if four:
            body += "01001" + direction + "10"
        else:
            body += "011" + direction + ("" if direction == "1" else "0")
        for d in range(4 if four else 1):
            axis = case // 2 if case < 4 else (i + j + d + case) % 2
            body += ("1100", "1111")[axis] + str((mb + i + j + d) % 2)
    return body


def four_vector_b(rig):
    for case in range(8):
        stream = _mapped_stream(
            unit(14, "0100000000011000"), partial(_four_modes, case)
        )
        name = f"bfour{case}"
        compare_stream(rig, name, stream, 15)
