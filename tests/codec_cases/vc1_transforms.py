"""VC-1 transform sizes, quadrant masks, and per-block coefficient runs."""

from .vc1_motion import chunk
from .vc1_units import compare_avi

# Prefixes indexed by nonempty quadrant masks, in raster order.
_MASKS = {
    4: (
        "01110 01100 00111 01011 01001 011010 "
        "0010 01010 011011 01000 0000 00110 0001 01111 1"
    ),
    7: (
        "1110 000 1000 1111 1010 00100 "
        "10111 1101 00101 1001 11001 0011 11000 10110 01"
    ),
    15: (
        "101 110 0010 010 1000 00000 11100 "
        "011 00001 0011 11101 0001 10011 10010 1111"
    ),
}

_MB_CODES = [
    "11 101110 1011111 00 10110 10101 01 100 10100 "
    "1011110001 101111001 101111011 101111000000 "
    "101111000001 10111100001 101111010",
    "110 0110 0011 0111 1111 1110 000 010 10 0010100 "
    "0010001 001011 001001 00100001 0010101 00100000",
    "110 000 1110 00101 010 011 0011 1111 10 0010000001 "
    "00100001 001001 00100000001 001000001 0010001 00100000000",
]
_BLOCK_CODES = [
    "11 10001 10000 00 10010 10011 01 101",
    "11 1000 1001 011 000 001 101 010",
    "01 100 1011 1010 110 111 000 001",
]


def _escape(q):
    return ("101" if q < 8 else "0001") + "11"


def _quantizer(q):
    return f"{q:05b}" + ("0" if q <= 8 else "") + ("1" if q <= 12 else "01")


def split_coefficients(mb, count, modulus, escape):
    fields = ""
    for k in range(count):
        fields += "0000011001"
        if mb == k == 0:
            fields += escape
        fields += f"{(mb + k) % modulus:06b}{mb % 2}00101"
    return fields


def _transform_fields(kind, q):
    fields = _quantizer(q)
    fields += "00000" + "00001" + f"{kind:02b}" + "110"
    for mb in range(80):
        fields += "0" + "010" + "000001"
        if kind == 3:
            pattern = 1 + mb % 15
            fields += _MASKS[q].split()[pattern - 1]
            count = pattern.bit_count()
        else:
            fields += ["0", "10", "11"][mb % 3]
            count = 2 if mb % 3 == 0 else 1
        fields += split_coefficients(
            mb, count, 16 if kind == 3 else 32, _escape(q)
        )
    return fields


def transforms(rig, header, extra, anchors):
    picture = anchors[-1]
    # Frame-level 8x4, 4x8 and 4x4 transforms, including
    # partially coded blocks and both internal edge orientations.
    split_fields = []
    header[extra : extra + 4] = bytes.fromhex("46a9880d")
    movie = bytearray(header)
    for kind in (1, 2, 3):
        for q in (4, 7, 15):
            fields = _transform_fields(kind, q)
            split_fields.append("00" + fields)
            movie += chunk(picture) + chunk("001" + fields)
    compare_avi(rig, "split", movie, 18)
    return split_fields


def _block_mask(code, j, rate, q):
    fields = ""
    choice = code % 8
    if j and code < 8:
        choice = (choice + j) % 8
        fields += _BLOCK_CODES[rate].split()[choice]
    if choice == 7:
        fields += _MASKS[q].split()[-1]
        count = 4
    elif j and code >= 8 and choice:
        fields += "0"
        count = 2
    else:
        count = 2 if choice in (3, 6) else 1
    return fields, count


def _changing_block(mb, j, rate, q):
    fields, count = _block_mask(mb % 16, j, rate, q)
    for k in range(count):
        fields += "0000011001"
        if mb == j == k == 0:
            fields += _escape(q)
        fields += f"{(mb + j + k) % 16:06b}{mb % 2}00101"
    return fields


def _changing_fields(rate, q):
    fields = _quantizer(q) + "00000" + "00000" + "110"
    for mb in range(80):
        code = mb % 16
        fields += "0" + "010" + "11" + _MB_CODES[rate].split()[code]
        for j in range(6):
            fields += _changing_block(mb, j, rate, q)
    return fields


def splits(rig, header, picture):
    # Select transform sizes per macroblock and per coded block.
    changing = []
    movie = bytearray(header)
    for rate, q in enumerate((4, 7, 15)):
        fields = _changing_fields(rate, q)
        changing.append("00" + fields)
        movie += chunk(picture) + chunk("001" + fields)
    compare_avi(rig, "changing", movie, 6)
    return changing
