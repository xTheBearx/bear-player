"""Synthetic AVC stream construction and MP4 offset relocation."""

from field_cabac import payload as field_cabac_payload


def relocate(data, shift):
    """Move every sample behind a large free box and promote stco to co64."""
    result = bytearray()
    while data:
        size = int.from_bytes(data[:4], "big")
        assert 8 <= size <= len(data)
        kind, payload, data = data[4:8], data[8:size], data[size:]
        if kind in (b"moov", b"trak", b"mdia", b"minf", b"stbl"):
            payload = relocate(payload, shift)
        if kind == b"stco":
            kind = b"co64"
            payload = payload[:8] + b"".join(
                (int.from_bytes(payload[i:i+4], "big")+shift).to_bytes(8, "big")
                for i in range(8, len(payload), 4))
        result.extend((8+len(payload)).to_bytes(4, "big")+kind+payload)
    return bytes(result)


def ue(n):
    data=bin(n+1)[2:]
    return '0'*(len(data)-1)+data
def nal(header,bits):
    bits+='1'
    bits+='0'*(-len(bits)%8)
    data=bytearray([0,0,0,1,header])
    for i in range(0,len(bits),8):
        n=int(bits[i:i+8],2)
        if data[-2:]==b'\0\0' and n<=3:
            data.append(3)
        data.append(n)
    return data


def field_pairs(bottom_first, temporal):
    # Main profile, POC type 0, two separately coded fields per display frame.
    sps = (
        "010011010000000000011110"
        + ue(0) * 4
        + ue(4)
        + "0"
        + ue(9)
        + ue(3)
        + "0011"
        + ue(0) * 3
        + ue(2)
        + "0"
    )
    pps = ue(0)*2 + '00' + ue(0)*3 + '001' + ue(0)*3 + '100'
    data = nal(103, sps) + nal(104, pps)
    for frame, kind in [(0,2), (2,2), (1,1), (4,0), (3,1)]:
        for side in range(2):
            parity = side ^ bottom_first
            idr = not frame and not side
            number = (frame+1)//2 + (kind==1)
            bits = ue(0) + ue(kind) + ue(0) + f'{number:04b}1{parity}'
            if idr:
                bits += ue(0)
            bits += f'{2*frame+side:04b}'
            if kind == 1:
                bits += str(int(not temporal)) + '1' + ue(1)*2
                # Put the opposite-parity field of frame 0 first in list 0.
                bits += (
                    "1" + ue(0) + ue(2 * number) + ue(3) + "0"
                    if frame == 1
                    else "00"
                )
                bits += ue(2)*2
                bits += '1' + ue(5) + ue(3) + '1' + (ue(7) + ue(2))*2 + '00'
                bits += '1' + ue(9) + ue(2) + '000'
            elif kind == 0:
                bits += '00'
            if kind != 1:
                bits += '00' if idr else '0'
            bits += ue(0) + ue(1)
            if kind == 2:
                for i in range(40):
                    bits += ue(25)
                    bits += '0' * (-len(bits)%8)
                    bits += f'{32+frame*20+parity*14+i:08b}'*256
                    bits += (
                        f"{91 + i + 20 * parity:08b}" * 64
                        + f"{163 - i - 20 * parity:08b}" * 64
                    )
            elif kind == 0:
                bits += (ue(0)*2 + ue(1) + ue(2) + ue(0))*40
            else:
                for i in range(40):
                    mode = i % 4
                    count = mode.bit_count()
                    bits += ue(0) + ue(mode) + str((i//4)%2)*count
                    bits += (ue(2) + ue(1))*count + ue(0)
            data += nal(101 if idr else 1 if kind == 1 else 65, bits)
    return data


def transition_samples(bits, kind, separate, parity):
    """Write the macroblock payload after the slice and parity bits."""
    for i in range(40 if separate else 80):
        if kind == 2:
            bits += ue(25)
            bits += '0'*(-len(bits)%8)
            for n,base in [(16,32),(8,64),(8,124)]:
                for y in range(n):
                    row = i//10*n+y
                    line = row*2+parity if separate else row
                    bits += f'{base+(line*3+i%10)%65+20*(line%2):08b}'*n
        elif kind == 0:
            bits += ue(0)*2+ue(1)+ue(3)+ue(0)
        else:
            mode = i%4
            bits += ue(0)+ue(mode)+ue(0)*(mode.bit_count()*2)+ue(0)
    return bits


def transitions(start_field, bottom_first, temporal):
    # PAFF without IDR between changes. Source lines and chroma differ by parity.
    sps = (
        "010011010000000000011110"
        + ue(0) * 4
        + ue(4)
        + "0"
        + ue(9)
        + ue(3)
        + "0011"
        + ue(0) * 3
        + ue(2)
        + "0"
    )
    pps = ue(0)*2 + '01' + ue(0)*3 + '000' + ue(0)*3 + '100'
    data = nal(103,sps) + nal(104,pps)
    for frame, kind in [(0,2),(2,0),(1,1),(4,0),(3,1),(5,0)]:
        separate = start_field ^ int(frame in (2,3,5))
        number = (frame+1)//2 + (kind==1)
        for side in range(1+separate):
            parity = side ^ bottom_first
            idr = not frame and not side
            bits = ue(0)+ue(kind)+ue(0)+f'{number:04b}{separate}'
            if separate:
                bits += str(parity)
            if idr:
                bits += ue(0)
            bits += f'{2*frame+(side if separate else bottom_first):04b}'
            if not separate:
                bits += ue(2 if bottom_first else 1)
            if kind == 1:
                bits += str(1-temporal)+'000'
            elif kind == 0:
                bits += '00'
            if kind != 1:
                bits += '00' if idr else '0'
            bits += ue(0)+ue(1)
            bits = transition_samples(bits, kind, separate, parity)
            data += nal(101 if idr else 1 if kind==1 else 65,bits)
    return data


def residual_pairs(bottom_first,large=False):
    sps = (
        "010011010000000000011110"
        + ue(0) * 4
        + ue(4)
        + "0"
        + ue(9)
        + ue(3)
        + "0011"
        + ue(0) * 3
        + ue(2)
        + "0"
    )
    pps = ue(0)*2 + '10' + ue(0)*3 + '000' + ue(0)*3 + '100'
    if large:
        sps = '01100100'+sps[8:24]+ue(0)+ue(1)+ue(0)*2+'00'+sps[25:]
        pps += '10'+ue(0)
    data = nal(103,sps)+nal(104,pps)
    for number, (frame, kind) in enumerate([(0,2),(2,0),(1,1)]):
        for side in range(2):
            idr = not frame and not side
            bits = ue(0)+ue(kind)+ue(0)+f'{number:04b}1{side^bottom_first}'
            if idr:
                bits += ue(0)
            bits += f'{2*frame+side:04b}'
            if kind == 1:
                bits += '1000'
            elif kind == 0:
                bits += '00'
            if kind != 1:
                bits += '00' if idr else '0'
            if kind != 2:
                bits += ue(0)
            bits += ue(0)+ue(1)
            bits += '1' * (-len(bits)%8)
            bits += "".join(
                f"{b:08b}" for b in field_cabac_payload(kind, side, large)
            )
            data += nal(101 if idr else 1 if kind == 1 else 65, bits)
    return data


def cabac_pairs():
    # Repackage entropy payloads from three synthetic gray 160x64 x264
    # frames as separate fields. No transform coefficients are present.
    # Main profile, qp=26, bframes=1, b-adapt=0, ref=1, no weights or deblock.
    sps = (
        "010011010000000000011110"
        + ue(0) * 4
        + ue(4)
        + "0"
        + ue(9)
        + ue(3)
        + "0011"
        + ue(0) * 3
        + ue(2)
        + "0"
    )
    data = nal(103, sps) + bytes.fromhex('0000000168ee32c8')
    payloads = [
        "0023e0",
        "2161",
        "fedace1ca881183ded955689b887d4744cb9c2bb63ff0800d1007ec1",
    ]
    for number, (frame, kind) in enumerate([(0, 2), (2, 0), (1, 1)]):
        for side in range(2):
            idr = not frame and not side
            bits = ue(0) + ue(kind) + ue(0) + f'{number:04b}1{side}'
            if idr:
                bits += ue(0)
            bits += f'{2*frame+side:04b}'
            if kind == 1:
                bits += '1000'
            elif kind == 0:
                bits += '00'
            if kind != 1:
                bits += '00' if idr else '0'
            if kind != 2:
                bits += ue(0)
            bits += ue([0, 3, 6][kind]) + ue(1)
            bits += '1' * (-len(bits)%8)
            data += bytes([0,0,0,1,101 if idr else 1 if kind == 1 else 65])
            data += int(bits, 2).to_bytes(
                len(bits) // 8, "big"
            ) + bytes.fromhex(payloads[kind])
    return data


def high12():
    # High 4:4:4 Predictive profile using the 4:2:0 subset, 12-bit samples.
    sps = (
        "11110100"
        + "00000000"
        + "00011110"
        + ue(0)
        + ue(1)
        + ue(4) * 2
        + "00"
        + ue(0)
        + ue(2)
        + ue(1)
        + "0"
        + ue(9)
        + ue(7)
        + "111"
        + ue(0) * 3
        + ue(4)
        + "0"
    )
    pps=ue(0)*2+'00'+ue(0)*3+'000'+ue(0)*3+'000'
    data=nal(103,sps)+nal(104,pps)
    for frame in range(2):
        bits=ue(0)+ue(2)+ue(0)+'0000'+ue(frame)+'00'+ue(0)
        for i in range(80):
            if i%10==0:
                bits+=ue(3)+ue(0)+ue(0)+'1'
            else:
                bits+=ue(25)
                bits+='0'*(-len(bits)%8)
                bits += "".join(
                    format(256 + (i * 27 + j * 5 + frame * 393) % 3504, "012b")
                    for j in range(256)
                )
                bits+=format(2048,'012b')*128
        data+=nal(101,bits)
    return data
