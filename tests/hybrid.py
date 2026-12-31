"""Build E-AC-3 frames with one six-block exponent region, ETSI E.2.4."""
import random


def checksum(data):
    crc=0
    for byte in data[2:-2]:
        crc^=byte<<8
        for _ in range(8):
            crc=((crc<<1)^(0x8005 if crc&32768 else 0))&65535
    data[-2:]=crc.to_bytes(2,"big")
    return bytes(data)


def _mantissas(mode, bins):
    width = [0,2,3,4,5,7,8,9,3,4,5,6,7,8,9,10,11,12,14,16]
    rng = random.Random(42)
    payload = f"{mode:02b}"
    # The scalar test uses only hebap 10 and 11, so all 73 bins have gains.
    if mode == 3:
        payload += "00101" * 25  # ternary digits 0,1,2
    elif mode:
        payload += "1" * 73
    for i, p in enumerate(bins):
        if p < 8:
            payload += f"{rng.getrandbits(width[p]):0{width[p]}b}"
            continue
        gain = i % 3 if mode == 3 else mode
        bits = width[p] - gain
        for j in range(6):
            # Exercise both signs of the outer quantizer in each gain mode.
            if gain and j < 2:
                payload += "1" + "0" * (bits - 1)
                length = width[p] - (gain == 1)
                payload += f"{j:01b}" + "01".ljust(length - 1, "0")
            else:
                payload += f"{rng.randrange(1 << (bits-2)):0{bits}b}"
    return payload


def packet(snr, mode, pointers, *, silent=False):
    # Mono 48 kHz, 1024 bytes, no coupling. Use fixed exponent 6 for
    # bins 0..72 so that gain and vector bit counts are deterministic.
    header = (f"{0x0b77:016b}" + "00000" + f"{511:011b}" + "00110010"
              + "10000" + "11111" + "0000")
    audio = ("01" + "00" + "00100000" + "00000" + "00000" + "1"
             + f"{snr:06b}" + "0000" + "0")
    block = "000" + "000000" + "0110" + "0111110" * 24 + "000"
    bins = [pointers[0]] * 28 + [pointers[1]] * 21 + [pointers[2]] * 24
    payload = _mantissas(mode, bins)
    if silent:
        # Scalar mode zero has fixed-width signed mantissas.
        assert mode == 0 and min(bins) >= 8
        payload = "0" * len(payload)
    frame = header + audio + block + payload + "0000" * 5
    return checksum(
        bytearray(int(frame.ljust(8192, "0"), 2).to_bytes(1024, "big"))
    )
