"""Pack VC-1 pictures and exercise mixed and refreshed motion."""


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


def _four_vectors(i, mb):
    fields = "010" if i < 4 else "11"
    for j in range(4):
        code = ("000000", "000011")[i % 2]
        if i >= 4 and j == 0:
            code = ("00111", "01101")[i % 2]
        fields += code + f"{(i + j + mb) % 4:02b}"
    if i >= 4:
        for k in (0, 4, 5):
            fields += "0000011001" + ("10111" if mb == k == 0 else "")
            fields += f"{(mb + k) % 64:06b}001111"
    return fields


def motion_bits(i):
    all_four = i in (2, 3)
    mode = "100110000" if all_four else "00110001"
    types = "1010" + "0" * 8 if all_four else "00000"
    fields = mode + types + "00000" + "0000110"
    for mb in range(80):
        four = all_four or mb % 3 != 2
        skip = mb % 5 == 4
        fields += ("" if all_four else str(int(four))) + str(int(skip))
        if skip:
            continue
        if four:
            fields += _four_vectors(i, mb)
        else:
            fields += "000000" + f"{(i + mb) % 4:02b}"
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


def _ac_bits(mb, j, escape):
    prefix = escape if j == 0 else ""
    return "0000011001" + prefix + f"{(mb + j) % 63:06b}{j % 2}00101"


def intra_coefficients(mb, escape, first):
    """Emit one escape header per picture, even with initial skipped blocks."""
    fields = ""
    for j in range(6):
        fields += (
            ("01" + str((mb + j) % 2)) if j % 2 else ("1" if j < 4 else "00")
        )
        if escape:
            fields += _ac_bits(mb, j, escape if first else "")
    return fields


def intra_bits(mb, i, escape):
    """Share intra block predictors across B pictures and P refresh."""
    fields = ("111" if escape else "001101") + str(i % 2)
    if escape:
        fields += "11"
    return fields + intra_coefficients(mb, escape, mb == 0)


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
            fields += "0" + intra_bits(mb, i, "000111" if i >= 2 else None)
        refresh.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (rig.root/"refresh.avi").write_bytes(movie)
    rig.ff("-i","refresh.avi","-c","copy","-packet_size","512","refresh.wmv")
    rig.compare_video("refresh.wmv",12)
    rig.example("seek","refresh.wmv")
    return refresh


def _partial_vectors(i, mb, count):
    fields = "0" + "010"
    for j in range(4):
        if j < count:
            fields += "111" if i >= 4 else "001101"
        else:
            fields += "000000" + f"{(mb + j) % 4:02b}"
    if count >= 2:
        fields += str(i % 2)
    return fields


def _partial_intra(i, mb, count):
    fields = ""
    for j in range(6):
        if j < count or (j >= 4 and count >= 3):
            fields += "01" + str((mb + j) % 2)
            if i >= 4 and j < 4:
                fields += _ac_bits(mb, j, "000111" if mb == 0 else "")
    return fields


def partial_motion(rig, header, picture):
    # Vary the number of intra luma blocks, crossing the threshold
    # for chroma intra coding. Only signal AC prediction with a neighbour.
    partial=[]
    movie=bytearray(header)
    for i,count in enumerate([1,2,3,4,2,3]):
        fields="0101101"+"1010"+"0"*8+"00000"+"0000110"
        for mb in range(80):
            fields += _partial_vectors(i, mb, count)
            fields += _partial_intra(i, mb, count)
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
