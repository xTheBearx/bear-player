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
