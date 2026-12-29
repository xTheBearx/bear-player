"""Synthetic codec regression vectors. FFmpeg is an independent test oracle only."""
import array
from field_cabac import payload as field_cabac_payload
from windows_wma import self_test as check_wma_comparator
import base64
import math
import json
import os
import subprocess as sp
import tempfile
from pathlib import Path


STEREO = ["-af", "aresample=rematrix_maxval=1", "-ac", "2"]


def ff(*args):
    return sp.check_output(["ffmpeg", "-nostdin", "-loglevel", "error", *args], cwd=root)


def example(name, *files):
    exe = Path("target/release/examples") / (name + (".exe" if os.name == "nt" else ""))
    return sp.check_output([exe, *(root / path for path in files)])


def check_modes(name, *expected):
    exe = Path("target/release/examples") / ("pcm.exe" if os.name == "nt" else "pcm")
    run = sp.run([exe, root/name, "--wma-modes"], check=True, capture_output=True)
    assert run.stderr.startswith(b"WMA_MODES "), name
    assert json.loads(run.stderr[10:]) == sorted(expected), (name, run.stderr)


def compare_audio(name, delay=0):
    actual = array.array("f", example("pcm", name))[delay * 2:]
    expected = array.array("f", ff("-i", name, "-f", "f32le", "-"))
    assert len(actual) >= len(expected) - 2048, name
    n = min(len(actual), len(expected))
    assert n > 8000 and max(actual) > 0.1
    rms = math.sqrt(sum((a-b)**2 for a, b in zip(actual, expected)) / n)
    print(name, "RMS error", rms)
    assert rms < 0.0001, (name, rms)


def native(name):
    """Decoded samples. Colours are converted at full precision, so bytes
    computed from shortened samples do not match the display."""
    example("conform", name, root/"samples.raw")
    return (root/"samples.raw").read_bytes()


def compare_video(name,frames=13,lossy_idct=False):
    if name in ("ten.h264","twelve.h264","ten.hevc","av1-10bit.ivf","av1-12bit.ivf"):
        depth = 12 if name in ("twelve.h264","av1-12bit.ivf") else 10
        full = ff("-i", name, "-vsync", "0", "-pix_fmt", f"yuv420p{depth}le", "-f", "rawvideo", "-")
        assert len(full) == frames * 57600 and native(name) == full, name
        print(name, frames, "matching pictures at", depth, "bits")
        return
    else:
        raw = ff("-i", name, "-vsync", "0", "-pix_fmt", "yuv420p", "-f", "rawvideo", "-")
    assert len(raw) == frames * 28800, name
    # Apply the player's documented limited-range BT.601 rounding to
    # the reference decoder's YUV, isolating errors in the AVC decoder.
    expected = bytearray()
    for pos in range(0, len(raw), 28800):
        for i in range(19200):
            y = 298 * (raw[pos+i] - 16)
            j = pos + 19200 + (i//320)*80 + i%160//2
            u, v = raw[j]-128, raw[j+4800]-128
            for c in (y+409*v, y-100*u-208*v, y+516*u):
                expected.append(max(0, min(255, (c+128) >> 8)))
    actual = example("rgb", name)
    if lossy_idct:
        # The MPEG IDCT permits rounding differences. Bound both individual
        # channel errors and drift in each predicted picture.
        assert len(actual) == len(expected)
        for k in range(0,len(actual),57600):
            delta=[abs(x-y) for x,y in zip(actual[k:k+57600],expected[k:k+57600])]
            assert max(delta)<=8 and sum(delta)<5760, (name,k,max(delta),sum(delta))
        print(name, frames, "frames within MPEG IDCT tolerance")
        return
    assert actual == expected, (name, sum(a != b for a, b in zip(actual, expected)))
    print(name, frames, "matching RGB frames")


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
    sps = '010011010000000000011110' + ue(0)*4 + ue(4) + '0' + ue(9) + ue(3) + '0011' + ue(0)*3 + ue(2) + '0'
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
                bits += '1' + ue(0) + ue(2*number) + ue(3) + '0' if frame == 1 else '00'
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
                    bits += f'{91+i+20*parity:08b}'*64 + f'{163-i-20*parity:08b}'*64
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


def transitions(start_field, bottom_first, temporal):
    # PAFF without IDR between changes. Source lines and chroma differ by parity.
    sps = '010011010000000000011110' + ue(0)*4 + ue(4) + '0' + ue(9) + ue(3) + '0011' + ue(0)*3 + ue(2) + '0'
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
            data += nal(101 if idr else 1 if kind==1 else 65,bits)
    return data



def residual_pairs(bottom_first,large=False):
    sps = '010011010000000000011110' + ue(0)*4 + ue(4) + '0' + ue(9) + ue(3) + '0011' + ue(0)*3 + ue(2) + '0'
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
            bits += ''.join(f'{b:08b}' for b in field_cabac_payload(kind,side,large))
            data += nal(101 if idr else 1 if kind == 1 else 65, bits)
    return data


def cabac_pairs():
    # Repackage entropy payloads from three synthetic gray 160x64 x264
    # frames as separate fields. No transform coefficients are present.
    # Main profile, qp=26, bframes=1, b-adapt=0, ref=1, no weights or deblock.
    sps = '010011010000000000011110' + ue(0)*4 + ue(4) + '0' + ue(9) + ue(3) + '0011' + ue(0)*3 + ue(2) + '0'
    data = nal(103, sps) + bytes.fromhex('0000000168ee32c8')
    payloads = ['0023e0', '2161', 'fedace1ca881183ded955689b887d4744cb9c2bb63ff0800d1007ec1']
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
            data += int(bits,2).to_bytes(len(bits)//8,'big') + bytes.fromhex(payloads[kind])
    return data


def high12():
    # High 4:4:4 Predictive profile using the 4:2:0 subset, 12-bit samples.
    sps='11110100'+'00000000'+'00011110'+ue(0)+ue(1)+ue(4)*2+'00'+ue(0)+ue(2)+ue(1)+'0'+ue(9)+ue(7)+'111'+ue(0)*3+ue(4)+'0'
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
                bits+=''.join(format(256+(i*27+j*5+frame*393)%3504,'012b') for j in range(256))
                bits+=format(2048,'012b')*128
        data+=nal(101,bits)
    return data


sp.run(["cargo", "build", "--release", "--locked", "--features", "wma-trace", "--examples"], check=True)
check_wma_comparator(Path("target/release/examples").resolve(), ["lossless-literal"])
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    # Fixed libaom keyframes so changes in the host encoder's partition
    # choices cannot silently change the modes under test. Lossless 4:2:0,
    # -cpu-used 6 -g 1 -crf 0. Flat fields and a three-level palette.
    for name,w,h,frames,encoded in [
        ("av1-0.ivf",256,192,4,
         "REtJRgAAIABBVjAxAAHAABkAAAABAAAABAAAAAAAAAAuAAAAAAAAAAAAAAASAAoLAAAAA7/9+bXyAIAyHRAAgAAAAEsX"
         "ytby1Mhk4tpr6tU+uSSIPTeyChOALgAAAAEAAAAAAAAAEgAKCwAAAAO//fm18gCAMh0QAIAAAABLF9wXO1MhlRVW+rVN"
         "Rxzyswly3CpvkC4AAAACAAAAAAAAABIACgsAAAADv/35tfIAgDIdEACAAAAASxfr2q1rxr3qy+4ebRog/Nmly/3hYfAt"
         "AAAAAwAAAAAAAAASAAoLAAAAA7/9+bXyAIAyHBAAgAAAAEr4CcbFW6j5rfVqmoMxD9ox1huRW+Q="
        ),
        ("av1-1.ivf",64,64,1,
         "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"
        ),
    ]:
        (root/name).write_bytes(base64.b64decode(encoded))
        raw=ff("-i",name,"-pix_fmt","yuv420p","-f","rawvideo","-")
        size=w*h
        assert len(raw)==size*3//2*frames
        expected=bytearray()
        for start in range(0,len(raw),size*3//2):
            for i in range(size):
                j=start+size+(i//w//2)*(w//2)+i%w//2
                y=298*(raw[start+i]-16)+128
                u,v=raw[j]-128,raw[j+size//4]-128
                expected.extend(max(0,min(255,x>>8)) for x in (y+409*v,y-100*u-208*v,y+516*u))
        assert example("rgb",name)==expected,name
        example("seek",name)
        print(name,frames,"lossless AV1 frames matched and seek OK")
    # Exercise frame-edge partitions, chroma-from-luma, palette caching
    # and directional prediction. Keep the comparison independent of
    # the encoder's decisions by using uncompressed source samples.
    for w,h,noise in [(160,120,False),(320,240,True),(640,360,True),(159,117,True),(17,31,True),
                      (384,64,True)]:
        import random
        size=w*h
        stride=(w+1)//2
        uv=stride*((h+1)//2)
        raw=(random.Random(201 if w==320 else 205).randbytes(size+uv*2)
             if noise else ff("-f","lavfi","-i","testsrc2=size=160x120:rate=4",
                              "-frames:v","4","-f","rawvideo","-"))
        options=["-cpu-used","6","-tiles","1x1"]
        if w==384:
            # Six repeated 64-pixel strips. The last strip can copy the
            # first across the four-column intra block copy delay.
            rng=random.Random(1022)
            raw=b"".join(rng.randbytes(n)*6 for n in (64,32,32) for _ in range(n))
            options=["-cpu-used","2","-enable-intrabc","1",
                     "-aom-params","tune-content=screen:sb-size=64"]
        name=f"av1-{w}x{h}.ivf"
        (root/"input.yuv").write_bytes(raw)
        ff("-f","rawvideo","-pix_fmt","yuv420p","-s",f"{w}x{h}","-i","input.yuv",
           "-c:v","libaom-av1","-crf","0","-g","1",*options,name)
        actual=example("rgb",name)
        expected=bytearray()
        for start in range(0,len(raw),size+uv*2):
            for i in range(size):
                j=start+size+(i//w//2)*stride+i%w//2
                y=298*(raw[start+i]-16)+128
                u,v=raw[j]-128,raw[j+uv]-128
                expected.extend(max(0,min(255,x>>8)) for x in (y+409*v,y-100*u-208*v,y+516*u))
        assert actual==expected,name
        example("seek",name)
        print(name,"partitioned AV1 pixels and seeking OK")

    for depth in (10,12):
        name=f"av1-{depth}bit.ivf"
        rng=random.Random(142)
        data=array.array("H",(rng.getrandbits(depth) for _ in range(160*120*3)))
        (root/"deep.yuv").write_bytes(data.tobytes())
        ff("-f","rawvideo","-pix_fmt",f"yuv420p{depth}le","-s","160x120","-i","deep.yuv",
           "-c:v","libaom-av1","-crf","0","-g","1","-cpu-used","6",name)
        compare_video(name,2)
        example("seek",name)

    # libaom film-grain-test=1 on five identical blue frames. Every
    # seed differs, and frame two inherits the key frame's CDFs.
    (root/"grain.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4AAoAAAABAAAABQAAAAAAAACbAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkAzKKARAAgABs"
        "K/hAAGYghkCmgMKg4iEOAUpBhmHGQgLCPqJ6wsrhAgACiAOLB40LUQ00ENUVGhIgADjAcKCEwKDQ2MD04RLhU2HQ"
        "EAjQEBAGnIqwCbpQEAnwEBALksxQC1D08BAKMBAQDDPs8AwRo5HvgBLlwBsgAEsXxJsjtTIWwBkPL7h5zM8Z1omf"
        "gIIAAAABAAAAAAAAABIAMn4wA4CAAABGgABAN7yeEAAZiCGQKaAwqDiIQ4BSkGGYcZCAsI+onrCyuECAAKIA4sHj"
        "QtRDTQQ1RUaEiAAOMBwoITAoNDYwPThEuFTYdAQCNAQEAacirAJulAQCfAQEAuSzFALUPTwEAowEBAMM+zwDBGjk"
        "e+AEuXAGyKZh5mGCAAAAAgAAAAAAAAASADJ+MATBAAIARoAAQDljPhAAGYghkCmgMKg4iEOAUpBhmHGQgLCPqJ6w"
        "srhAgACiAOLB40LUQ00ENUVGhIgADjAcKCEwKDQ2MD04RLhU2HQEAjQEBAGnIqwCbpQEAnwEBALksxQC1D08BAKM"
        "BAQDDPs8AwRo5HvgBLlwBsin8wRAgQAAAAMAAAAAAAAAEgAyfTAGwgQEAEaAAEA7Cd4QABmIIZApoDCoOIhDgFKQ"
        "YZhxkICwj6iesLK4QIAAogDiweNC1ENNBDVFRoSIAA4wHCghMCg0NjA9OES4VNh0BAI0BAQBpyKsAm6UBAJ8BAQC"
        "5LMUAtQ9PAQCjAQEAwz7PAMEaOR74AS5cAbIqQa0gQAAAAQAAAAAAAAAEgAyfTAIxAiGAEaAAEA8sH4QABmIIZAp"
        "oDCoOIhDgFKQYZhxkICwj6iesLK4QIAAogDiweNC1ENNBDVFRoSIAA4wHCghMCg0NjA9OES4VNh0BAI0BAQBpyKs"
        "Am6UBAJ8BAQC5LMUAtQ9PAQCjAQEAwz7PAMEaOR74AS5cAbIqSzg"
    ))
    compare_video("grain.ivf",5)
    example("seek","grain.ivf")

    # Fixed libaom 3.12.1 CRF 32 (0x67bb9d) and filtered intra CRF 43 (0xe03298). Keep the
    # encoder's transform and filter decisions stable across CI versions.
    # CRF 25 fixtures cover chroma gradients and mixed 16x16 intra modes.
    # The 80x80 CRF 20 clips exercise split luma and diagonal prediction.
    # Hard edges exercise quantized palettes and 8x16 / 16x8 blocks.
    # testsrc, Mandelbrot and testsrc2 exercise single-axis residuals,
    # rectangular edge extension and chroma shared by 4x4 luma blocks.
    for vector,(depth,w,h,encoded) in enumerate([
        (8,32,32,
         "REtJRgAAIABBVjAxIAAgABkAAAABAAAAAQAAAAAAAAAhAAAAAAAAAAAAAAASAAoKAAAAAif+bXyAIDIREADWAAACgAAAEKOn6sUV5Mg="),
        (8,160,120,
         "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAAQAAAAAAAAAmAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATIWEACQAAAA"
         "oAAgAcTI3MljTSl8pkZXJg=="),
        (10,64,64,
         "REtJRgAAIABBVjAxQABAABkAAAABAAAAAQAAAAAAAAAgAAAAAAAAAAAAAAASAAoKAAAAAq//m18oCDIQEADAAAAC"
         "gAAACgGaP5ElEg=="),
        (12,32,32,
         "REtJRgAAIABBVjAxIAAgABkAAAABAAAAAQAAAAAAAAAgAAAAAAAAAAAAAAASAAoKQAAAAif+bXyxhDIQEADAAAAC"
         "gAAAAuWGF2eu9A=="),
        (12,96,96,
         "REtJRgAAIABBVjAxYABgABkAAAABAAAAAQAAAAAAAAA+AAAAAAAAAAAAAAASAAoLQAAAAzX75tfLGEAyLRQAIyAAgghCS64ADyb2AlCCVsj6KcUrZN56gte9/pDkJIvjgxfmC8+e1GlSgA=="),
        (8,96,96,
         "REtJRgAAIABBVjAxYABgABkAAAABAAAAAQAAAAAAAAA2AAAAAAAAAAAAAAASAAoKAAAAAzX75tfIAjImFAAjIAAAJAAgFVyV/7B8cedv2GVi3Vg2O0b7zpxUz9HmOhrbJ5g="),
        (8,64,64,
         "REtJRgAAIABBVjAxQABAABkAAAABAAAAAQAAAAAAAAAmAAAAAAAAAAAAAAASAAoKAAAAAq//m18gCDIWEACyAAACSwAACtB+5BP1Gwm/YU9oQA=="),
        (10,160,160,
         "REtJRgAAIABBVjAxoACgABkAAAABAAAAAQAAAAAAAABlAAAAAAAAAAAAAAASAAoLAAAAA7z8+bXygIAyVBAAjIAAAJAAAArQfuQSrpNQ7W0M2TZS3vyVeGlyJJOgpjd5Uset+9FSX7jZ0lzPfZVr0nNZosSw9qDAetBYHmjS1nNlT9vYgUwWTbi5N+GBrMmhPQ=="),
        (12,80,80,
         "REtJRgAAIABBVjAxUABQABkAAAABAAAAAQAAAAAAAAAuAAAAAAAAAAAAAAASAAoLQAAAAzT55tfLGEAyHRQAIoAAggACS4AADyb7UYEwus9mn6V0B/DOkhIQ"),
        (8,80,80,
         "REtJRgAAIABBVjAxUABQABkAAAABAAAAAQAAAAAAAAApAAAAAAAAAAAAAAASAAoKAAAAAzT55tfIAjIZFAAigAAAJAAIA2RpjRp3uPjdjaavr7mVoA=="),
        (8,64,64,
         "REtJRgAAIABBVjAxQABAABkAAAABAAAAAQAAAAAAAAAnAAAAAAAAAAAAAAASAAoKAAAAAq//m18gCDIXFAAsgAAAkAAg2HW8ixU9ARjAN5VGPoA="),
        (8,32,32,
         "REtJRgAAIABBVjAxIAAgABkAAAABAAAAAQAAAAAAAAAkAAAAAAAAAAAAAAASAAoKAAAAAif+bXyAIDIUFAA0AAAAoAAgxXdYrSnr6FI8E0A="),
        (8,16,16,
         "REtJRgAAIABBVjAxEAAQABkAAAABAAAAAQAAAAAAAAAgAAAAAAAAAAAAAAASAAoKAAAAAZ/5tfIAgDIQFAA0AAAAoAAAo+dHlw18sA=="),
        (8,32,32,
         "REtJRgAAIABBVjAxIAAgABkAAAABAAAAAQAAAAAAAACcAQAAAAAAAAAAAAASAAoKAAAAAif+bXyAIDKLAxAAsgBB"
         "BBAkuujPXorB6KXd+7RnY/d4rLCFAgvKWIXNDHIlwhRn/6E4EleNBwg8xN8AAKxOuYwl0ZsLpg944PUR4BemnG98"
         "F4MUzooeLs3AWrRaVSMtAfyP4GeeeZNchXI6xFfoab/Wt0FS+v18v4hO0BXHysUu3pgtQ7QnbSmlvgakO2oCuIH6"
         "ErQuuODRMKwFxmMes69T00jGHdV9ZDqct1UVWCQKqSfotGdo5FcTx1taRT+18kVOwXNipUtV0dGtBXWLK6SkBuhO"
         "cjWNneGNRVKfzEWK4XjUYcXeJYnhTYjR1xkcjGSLPHWree+EX8x9Mj3VUU9kbpXVfjiMbhGY+mYStpBKuNrVXGWd"
         "zs1qvkpb0tsP+dtLGzWYE4oKCKvCX2YqETtegrGLj9sXoiRCZpLec3Yz3G+jeonGMcyKz+vCGtqitpIs05F3AIa1"
         "toBmhpIK40gYNNTlNn7G3qJ8AuMAnh8JEN/dsvhU9/mqh1GCSbzXpisem+dGQ4HbmAVvn75dJT1ATuCw"),
        (8,128,128,
         "REtJRgAAIABBVjAxgACAABkAAAABAAAAAQAAAAAAAAAXBQAAAAAAAAAAAAASAAoKAAAAAzf/5tfIAjKGChAAlAAm"
         "mosKLrLBZl+gbMVsADkKa9wFXs2Mt/4rZGWcloyQdeA5Wu792p+5kbhm6h3mK4wrufNTucYogsq3VOMLpdrmmQjX"
         "xyg0l+mnM/TMsNjRpY2iI+q57FYG2dAuelhy35O3XrnxA9Ffcp3sbR1N4jVU2fhuHdtbLGaghgBDRWzF9x6mNJCt"
         "ocUfb3vEhM7a5t5E4pRHtAuT0O4+gG4HlJZunHzBhwV8dqdgjKuB6B30t+BMeQpz10wNHlF7HD1YDW//3nWOdkc0"
         "EIv3dtb4u2Ve6xfc2+iaKaYL4d0sPecj8Xv9Hq5mG+iFYiFXmHXbjxEyNwCJ9fh0Yr6sDjZB0UsTcSzPCht2xyjA"
         "lug3p4QwK9XZWZtzfEMmWUyzolfvxan2I2koMq3Kza/Kj59WZWEJQ9EuuJO/86pbNXq/LeeI2FZIKj/lMQd8IvGR"
         "CmRqiqiv4AFztKgWwVy0IvWeU5g2K+7wcduQTPKTXjKG++eq0Kw2LEgqp0todcTJ6KOwE1mCXQKRrQ51I0bQqszW"
         "pnwWGY8XQSyPrCiVmrLnO5KFOMgADWq+rQUVvGJlOfXMns2b72yrMmrzJpc+GEZvLvy+7pEdWaelY5mjqOrBJevC"
         "K5h2Ep7JIZqGMi2HAqTPAJEAw65Q7MaP/LiKaQ68gHDKXfo5aK2g2cus2ETIl6p0vPaVIt3FQj1CIqzfV9V5ofWV"
         "JQxO/q6kf3u546GPfVpfx0QmENJazxUv/I8JGsr7wJWk3pbwDBX5n9iTVqFNvseSeoFlK/mFrI2mi5oN6madC85d"
         "JSEa3ZV+qVrSXCTPPBXsZd8bCo1UmygwyLQDu/cb8nOesTULn8n+OZJ1cxYUW1j/pe9GCMRuUNEmfY7a3IlNDP4J"
         "3Nwisiw6e6rZqMArFGnq4npdSzQoo8GMI331o/emNgTiaVhuZDW4b035cWLPKRhpR1XTtJn2Xufm6AQWcsoABeZB"
         "StDgTguKUeQbzw+rDW2cxYlSlOPsiN2NumGa6woiK5eUmx3HKooX/C6gtFPwkY528Ve87nE6u5uqUcCK1w10ty2G"
         "uB2JuuWMWTGZ1Z76YBRo8WUXpUycs0E4UZ9t+plVK8FZMnR53bNQkBOq62L6lbRiwkepX+OuCNVZt/G3GgqnqTEk"
         "GxlhT9LL1sTrQBBzA+g914ll2yjjmxX5SMGPP9qnSpn5ZqaiK36jcz0O0oWir17WzUMxBWs8C6z6LmI9kRWWOaCa"
         "NvHRw6vYIb+fUjpyZmBMtNvOgHeR+iRrjc6kcMpcTsTtLqmwr+aTmfu1s056bEKnpnWBip0HYD56hoTPL7Xladk0"
         "HhNYg7yG7A8Bd/CXWgoguKid+th1AZzCKrO0LAR52lUirH4jeeNiaQWGPYByeeS2kW1Ees+TQAYtdMkZNloCJbZW"
         "pR2BOVZ6yNwVqTTIkQ1k5MRUTvv4sHjWtiWNFYQEwXlzgVA/tXdc8LMc2vBnHaKsjMPS3NVtiFsOoyL7NCaICo6k"
         "c2lKg+BFy3PYkq9mjuJrQ3HE0c84wGxNky/liM1dzoUa03zeYVxPrpntACJ/uhfJHtrdyS3zjN1EpVz5qb2Q6AE6"
         "s4p75ERMSffrFmUabJMWwVYZjeOvFJOgo0zNMysOcCWq25nJ9oTOtvDkRXd/HHEmRd8o5+T7sqfyQyDxKisWFpwu"
         "jut5RMvirhLlW69LgeLcDq6FjhLZv7FLrhRw"),
        (8,64,64,
         "REtJRgAAIABBVjAxQABAABkAAAABAAAAAQAAAAAAAACrAgAAAAAAAAAAAAASAAoKAAAAAq//m18gCDKaBRQALIAG"
         "GOIJAgrbcglJTWT/WXJqyUyqfTh0mCT14TE/OOAKC+maguMH+AEtYLcf8uAZGIW71Wr2nvwAk8jYU1usBBBc+KVQ"
         "GIbcDyTSqka4SHHDC2DWCJjMM+uSLvYcbzGS/lS3W49LxiUjhe1hMHOofGa83bdz7h4gxLVaMCITkx74WGXD/dTD"
         "rQhCOMhWzxhcjEcQCTmblmxlcvwEN7K6uLHX7HxK3v8fpjlmjffiNE0l1KqvDza+0DL/RmrmiU49n0yr4XN6eafY"
         "5vlbvbtASszwo50rWDnnW0YDgfWKzAieCWQaYU36gUH/yflQlBuXr4CNC/0Dacy4Cha+YKlfHkQB0GlIZASoQA8F"
         "u1YzyZa/igGGfvsy7vDWq/1NL4Qd+Ucn/Uer37Y8mTkj8W0SdKBtlgwqNWD8zqnxe2e2cXjXsSFyCOCAdxzIDIp7"
         "6ZWAFYwKFZmxxXmWxgzQrnWfujVQBZI61pBQ+jKoBZin6Pc9ik0Idze2qLDm4ald8T+lxiT21AfPjEmNnt9uSAYJ"
         "MB+ri26Gfsi58Dq3h/sRrLyT0L3+ccNbVz4u0omubKs+IUkRCh/3pRH7RmyQtRqeJK3mDe60DojVWCZ12XX0wuW+"
         "2kTZ/aBhqzGH/I0K/QH+sD2/wfn4J9najKp7nA4g+WmbSA06tZkleK4PY+vHuC2KD+0DdlyLbU1IoPg+Axcxvnk4"
         "F+lhKmjbEZSp4npmGtvJiXe8eTXPp2dWBgX6q1m9WXPbajj+uvKyyMj/kmfAO6NCho46b4FPXGSWMFpUavbaAfJv"
         "V+Kd7pmrlDT49pSQ2H/+ZGOfhGVX3+q3r8KSRp3bWuc+ZpFf0PANNwGHJtQyl+eJOKJ6uSHioUbwEG0D1+U3kR+Z"
         "gA=="),
        (8,256,256,
         "REtJRgAAIABBVjAxAAEAARkAAAABAAAAAQAAAAAAAACwAQAAAAAAAAAAAAASAAoLAAAAA7//+bXyAIAyngMUACMg"
         "AgiyIlusuugBtdRwvGwSpUtvv4LJUkkte5hzlzlOe63E5WC7j5SZFjlaUt8NM9ZdNgWBqu7Ma6VV3B5f+/I812CC"
         "Nzk7GC5HsE6IVXQ+RppMv0jifGGtoNE3FArnuPVF7URfcMRq1lpGH57QJk3AyIFKJzPDFd5NQUINnMg8v+YuSpnE"
         "OJov18MOQSyCQqVepcYtI5CH3tGccTKYkbzVr6d9vnw64Zk9n+YrtIT+/ZpQ+QBFuZJPDyCq0qPr+HazmNtWeROg"
         "pHw4+6MayemIzF/E/F3mRCHYUOlCpZxYk5nWR0Q1SPv2dcDo1D5pN1IFDv5WlpvCmCW2VJpQ2UVr1KXN8jqm5m9R"
         "GzkXd1Lr2VnekytNoD167gRrItw5jUi1gTwXNflNFSKGOUP8/L7jWyHL4BAO3VUcmTOu+HNwPgzlt9fPZmeNpJfN"
         "RQ3M5MM2tcPYvZmn7fU/JLUO+rAKr2Dfbpeabu5U6XfEehp6313vsSYZ+QT0NjkzmB2MqZfRLaOWanFz7LSbeAZd"
         "VqTr1Q7e5lqZW6UYpPA="),
    ]):
        name=f"quant-{vector}-{depth}-{w}.ivf"
        (root/name).write_bytes(base64.b64decode(encoded))
        raw=ff("-i",name,"-f","rawvideo","-")
        if depth>8:
            assert len(raw)==w*h*3 and native(name)==raw,name
            example("seek",name)
            continue
        assert len(raw)==w*h*3//2
        expected=bytearray()
        for i in range(w*h):
            k=w*h+(i//w//2)*(w//2)+(i%w)//2
            y=298*(raw[i]-16)+128
            u,v=raw[k]-128,raw[k+w*h//4]-128
            expected.extend(max(0,min(255,x>>8)) for x in (y+409*v,y-100*u-208*v,y+516*u))
        assert example("rgb",name)==expected
        example("seek",name)
        print(name,"quantized AV1 pixels and seeking OK")

    # Quantized SMPTE bars with five prediction-only pictures and deblocking.
    (root/"predicted.ivf").write_bytes(base64.b64decode(
         "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABgAAAAAAAADiAAAAAAAAAAAAAAASAAoNAAAAA7T/c2vkQICBQTLOARQA"
         "INABBAACAICA1/5iAVFi0Mz3Z9ufAtCSWhXQArVe1XpynWIRvpoFXQ4j3+RNtukTH6PYDUuuBpCn7yIjJufwRdBl"
         "zcegt6sj+OiVoriQ3bMbRtDv3UlXoeH85k/HXv/8kmbnGdXITljqEwv4IS0ngX1It72q8pi0tp3yOQYgSXF59x+x"
         "bitTx2FVsxwtfJpHWFKB12a1u1Y2IBX/nZaOllTXIl5X7vmzDc1YW53AealZYdlwQcvYI45TD+4XamgWv6RdUZO0"
         "BzkET36sGgAAAAEAAAAAAAAAEgAyFjMBwEAAAAaOgAQQAAkAAIAAl74SSaAZAAAAAgAAAAAAAAASADIVMwJggAEA"
         "BooABBAACQAAgACcV8tAGAAAAAMAAAAAAAAAEgAyFDMDYQICAAaKAAQQAAkAAIAAn036GAAAAAQAAAAAAAAAEgAy"
         "FDMEYgRDAAaKAAQQAAkAAIAAoNYwGAAAAAUAAAAAAAAAEgAyFDMFZAaMAAaKAAQQAAkAAIAAoiGA"))
    compare_video("predicted.ivf",6)
    example("seek","predicted.ivf")
    # Moving quantized gradients with nonzero inter residuals (libaom, lag 0).
    (root/"gradient-2.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAAAfAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATIPEACCYAAA"
        "gAAAABqvNTKoPAAAAAEAAAAAAAAAEgAyODADgIAAAEaGYAAAguAIAMJQSMYzkrHeLIIU3h7Xvak7o7C9qdDIvzuD"
        "K0vU5c1jTH1Gh1h5VInAQgAAAAIAAAAAAAAAEgAyPjAEwQACAEaGYAAAgAAIAMni7gGjF0McoX3ZLqhXhmU990Gs"
        "YNFn64Hra+5EB5znnEIp1lQjWiJk0hliB0B1QwAAAAMAAAAAAAAAEgAyPzAGwgQEAEaGYAAAguAIAMpOHGD9IPJJ"
        "gb8BZg/AlhUr1HENl7oHrRZIpbfZlmj/JIFvX3saDOoi5Qe4ibSXhA=="
    ))
    compare_video("gradient-2.ivf",4)
    example("seek","gradient-2.ivf")
    (root/"gradient-4.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAABJAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATI5EACGoAAA"
        "huAAAgJ+rnObjzdxHvlpUVQjb9iEQOCSl8RqhjKykO8u6481sHvRBTd4+Tz134zX4yvgIQAAAAEAAAAAAAAAEgAy"
        "HTADgIAAAEaOgAggAAkAAIAAEBJHplFB4/9+Y7CAKgAAAAIAAAAAAAAAEgAyJjAEwQACAEaKAAggAAkCAIAAT3yO"
        "dlEiEPRWw3eBqO15Ap9dFFaAHwAAAAMAAAAAAAAAEgAyGzAGwgQEAEaKAAggAAkuAIAAY1nOPoEX3Dp1LA=="
    ))
    compare_video("gradient-4.ivf",4)
    example("seek","gradient-4.ivf")
    (root/"gradient-5.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAADxAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATLgARAAgmAI"
        "IAAILAAHKe1lS53267FKJyxYvG9dXjuvRHluys8ItiwPRsfMDEAf9WHH2I9EIQJOQ6ygRyAIpeKl28bq9qA0YlCC"
        "xgUy1HkVxESNqhnxOdFgsxIWYkajGjC0m6duvtoZ0ok0+uGJ0KJKQceIbpdBheMAEZCNzxJlJOC0v4qOt+8Fif1a"
        "uRnCq8p2uVts5JrS5935o5BfwfPb3E4cowc7Ov2fvarE8XTBLKG0zU6kHjNE7pLUMjnEBM4IApGr1IJAJFcMqS5P"
        "ateLavpkjCsVhN5b5AoZ4rb4PouAgAAAAAEAAAAAAAAAEgAyfDADgIAAAEaGYAggAAhsACAIAMmbjcrfqd40Oxg2"
        "NDPV4M8LwVSehFZr24eVMk8sDZzS68hcQvGwHFBOuIw/7gr70OiVrZ1RdJBOB0A1OfiRKa6ojDsvLcwzNDjP6FYR"
        "VVCCNiaDPwVcKkPQVSqGID9zZ+immbOdD2GOYR58AAAAAgAAAAAAAAASADJ4MATBAAIARoZgCCAACCwAgAC3rLx6"
        "CZkF9N0x1NmerZ2v631Vs4CJbSs9VaNwTJu3Q0ofCbBiTIwy3zol/M9eWEzx2t98zNUnvUXqns4yyBN7MBtrNfBe"
        "G56FCAYmd5NYIZc1DjPd3Jqn0nwfB88uY0plnGQ/ht38ZAAAAAMAAAAAAAAAEgAyYDAGwgQEAEaGYAAAgsAIANHL"
        "bDYi2Q7waGQO8JCs1uofKAXP40Jj0dfbW6pP4HbIGZWQ5/Uc+mEM9wCB88OWUYLEoZZv6LslRKWDZEvN60cMdHe/"
        "s6xUtdxQ655HxfQQYA=="
    ))
    compare_video("gradient-5.ivf",4)
    example("seek","gradient-5.ivf")

    # testsrc2, 160x120, libaom CRF 40, lag 0. Intra transforms inside
    # inter pictures inherit probabilities with fresh adaptation counters.
    (root/"quant-motion.ivf").write_bytes(base64.b64decode(
        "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"
        "aqVRYKA="
    ))
    compare_video("quant-motion.ivf",12)
    example("seek","quant-motion.ivf")

    # Each inter packet decodes a hidden picture and shows its refreshed slot.
    (root/"stored.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAABJAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATI5EACGoAAA"
        "huAAAgJ+rnObjzdxHvlpUVQjb9iEQOCSl8RqhjKykO8u6481sHvRBTd4+Tz134zX4yvgJAAAAAEAAAAAAAAAEgAy"
        "HSgBwEAAACNHQAQQAASAAEAAEBJHplFB4/9+Y7CAGgGYLQAAAAIAAAAAAAAAEgAyJigCYIABACNFAAQQAASBAEAA"
        "T3yOdlEiEPRWw3eBqO15Ap9dFFaAGgGoIgAAAAMAAAAAAAAAEgAyGygDYQICACNFAAQQAASXAEAAY1nOPoEX3Dp1"
        "LBoBuA=="
    ))
    compare_video("stored.ivf",4)
    example("seek","stored.ivf")

    # libaom deltaq-mode=2 with superblock quantizer changes in key and inter pictures.
    (root/"adaptive-q.ivf").write_bytes(base64.b64decode(
        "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"
    ))
    compare_video("adaptive-q.ivf",6)
    example("seek","adaptive-q.ivf")

    # Static bars with alternate references, hidden frames and two-reference skip mode.
    (root/"skip-pair.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAFAAAAAAAAADiAAAAAAAAAAAAAAASAAoNAAAAA7T/c2vkQICBQTLOARQA"
        "IZABBAACAACA1/5iAYNe3JPdn258C0JJaFdACtV7VenGd1BG98rcNFgUnkTbbpEx+j2A1LrgaQp+8iIybn8EXQZc"
        "3HoLerI/jolaK4kN2zGrMiL8zpDamfm5k/HXv/8kmbnGdXITljqEwv4IS0ngX1It72q8pi0tp3yOQYgSXF59x+xb"
        "itTx2FVsxwtfJpHWFKB12a1u1Y2IBX/nZaOlkytQCxcWiXcp4B/G5r1lOnCQu+mnhRUjzlkBLo52XUbL4Ogr2rEE"
        "i2jUCXfQcAAAAAEAAAAAAAAAEgAyFSEJ8CAAAAGlAAEEAAKAACAAmSaxajIUKQTwQAAAUaPQAQQAAkAAcACc9dYy"
        "FCkCQIAAIEGkKAEEAAKAAHAApQeAMhMpAUEAADRBpKABBAACgABwAKuaMhQzAeQAEIyGlAAEEAAKAAHAAJz11gUA"
        "AAACAAAAAAAAABIAGgHIGAAAAAMAAAAAAAAAEgAyFDMDKAlAaIaUAAQQAAoAAcAApQeABQAAAAQAAAAAAAAAEgAa"
        "AbgsAAAABQAAAAAAAAASADITKQMoA9AqQaRoAQQAAoAAcACyWDITMwUkB6DohpQABBAACgABwACrmgUAAAAGAAAA"
        "AAAAABIAGgH4FwAAAAcAAAAAAAAAEgAyEzMHIg9YWIaSgAQQAAoAAcAAslgXAAAACAAAAAAAAAASADITMwgICehM"
        "hpQABBAACgABwAC4MAUAAAAJAAAAAAAAABIAGgGoQQAAAAoAAAAAAAAAEgAyEykHQILQekGkKAEEAAKAAHAAuDAy"
        "EykFwgLQPkGkaAEEAAKAAHAAvaAyEzMKMAWgrIaUAAQQAAoAAcAAvaAFAAAACwAAAAAAAAASABoB2BcAAAAMAAAA"
        "AAAAABIAMhMzDCIL0HiGkoAEEAAKAAHAAMLAFwAAAA0AAAAAAAAAEgAyEzMNCAl4aIaUAAQQAAoAAcAAx0AFAAAA"
        "DgAAAAAAAAASABoBuCwAAAAPAAAAAAAAABIAMhMpCEBD0F5BpGgBBAACgABwAMLAMhMzDzAHoFSGlAAEEAAKAAHA"
        "AMyABQAAABAAAAAAAAAAEgAaAagXAAAAEQAAAAAAAAASADITMxEkBdjQhpKABBAACgABwADQgBcAAAASAAAAAAAA"
        "ABIAMhMzEgIKuHiGlAAEEAAKAAHAANWAGQAAABMAAAAAAAAAEgAyFTMTAAlQ7IaUAAQQAAoAAIAA5w81ZA=="
    ))
    compare_video("skip-pair.ivf",20)
    example("seek","skip-pair.ivf")
    # Moving cosine gradients, nonzero paired temporal motion and subpixel prediction.
    (root/"paired-2.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAFAAAAAAAAAA5AAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATIpFAAieDBB"
        "AABJcACD4q82ozXiR46Z+BSv4FhQu0S4xHcxUWxPWBYEqsZuAAAAAQAAAAAAAAASADIbIQnwIAAAEaOIMAAEgABA"
        "AJhXiXB2N5SOXXCAMhMpBPBAAABBpHAAACgABwCc4Q5gMhEpAkCAACBBpLgAACgABwCkTDIRKQFBAAA0QaToAAAo"
        "AAcAqRAyEjIB5AAQjINLQAAAUAAOAJzrYAUAAAACAAAAAAAAABIAGgHIFQAAAAMAAAAAAAAAEgAyETIDKAlAaINL"
        "QAAAUAAOAKPYBQAAAAQAAAAAAAAAEgAaAbgoAAAABQAAAAAAAAASADIRKQMoA9AqQaTYAAAoAAcArMAyETIFJAeg"
        "6INLQAAAUAAOAKggBQAAAAYAAAAAAAAAEgAaAfgVAAAABwAAAAAAAAASADIRMgciD1hYg0pgAABQAA4Aq0AVAAAA"
        "CAAAAAAAAAASADIRMggICehMg0tAAABQAA4ArIAFAAAACQAAAAAAAAASABoBqDkAAAAKAAAAAAAAABIAMhEpB0CC"
        "0HpBpHgAACgABwCugDIQKQXCAtA+QaUIAAAoAAcArzIQMgowBaCsg0tAAABQAA4ArQUAAAALAAAAAAAAABIAGgHY"
        "FAAAAAwAAAAAAAAAEgAyEDIMIgvQeINKIAAAUAAOAKoUAAAADQAAAAAAAAASADIQMg0ICXhog0tAAABQAA4ApgUA"
        "AAAOAAAAAAAAABIAGgG4JgAAAA8AAAAAAAAAEgAyECkIQEPQXkGlCAAAKAAHAK4yEDIPMAegVINLQAAAUAAOAKQF"
        "AAAAEAAAAAAAAAASABoBqBQAAAARAAAAAAAAABIAMhAyESQF2NCDSiAAAFAADgCcFAAAABIAAAAAAAAAEgAyEDIS"
        "Agq4eINLQAAAUAAOAJgWAAAAEwAAAAAAAAASADISMhMACVDsg0tAAABQAAQA5wuT"
    ))
    compare_video("paired-2.ivf",20)
    example("seek","paired-2.ivf")
    (root/"paired-3.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAFAAAAAAAAABPAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATI/EACKQMAA"
        "ElwAGuMJoqWeaDFRctUAp8tTDi1na7EOsv6Cs2gOUo7E28h0KTr9PMi3cvDUTfmE5iHT1ZCb4QCAaAAAAAEAAAAA"
        "AAAAEgAyJSAO4EAAACNHAGAACS4AgACYV9oPDD1woJVS8hpl0KWP4WGbZsYyEygH4IAAAKNGYAAASAAEAJklz48y"
        "FCgDgQAAQKNH0GAACQAAgACcvatQMhIwA8QAANEGk2AAAKAAHACc62AVAAAAAgAAAAAAAAASADIRMAQIEADRBpaA"
        "AACgABwAo9gFAAAAAwAAAAAAAAASABoBuCkAAAAEAAAAAAAAABIAMhIoBQgHYECDSbAAAFAABACd5fsyETAIYA7B"
        "kQaWgAAAoAAcAKggBQAAAAUAAAAAAAAAEgAaAegVAAAABgAAAAAAAAASADIRMAxEG7CpBpaAAACgABwAq0AFAAAA"
        "BwAAAAAAAAASABoBqCkAAAAIAAAAAAAAABIAMhIoCkQFMOyjRvAAAEgABACefrwyETAQQgpheQaTYAAAoAAcAKyA"
        "FAAAAAkAAAAAAAAAEgAyEDASIA1BcQaWgAAAoAAcAK0FAAAACgAAAAAAAAASABoB2CgAAAALAAAAAAAAABIAMhIo"
        "DAgL2FCjR8AAAEgABACdgNAyEDAWRBexkQaWgAAAoAAcAKoFAAAADAAAAAAAAAASABoB6BQAAAANAAAAAAAAABIA"
        "MhAwGkEaUdkGkkAAAKAAHACmFgAAAA4AAAAAAAAAEgAyEjAcAAtBeQaWgAAAoAAIANwJz0YAAAAPAAAAAAAAABIA"
        "MhogE2EFoReDSOBgAAouAIAAnd6jpsKQVNHa4DIUKBAwBaEVo0fwYAAJAACAAJucmsAyEDAeCAtDwwaWgAAAoAAc"
        "AKQFAAAAEAAAAAAAAAASABoB+BQAAAARAAAAAAAAABIAMhAwIkQeojMGkoAAAKAAHACcFAAAABIAAAAAAAAAEgAy"
        "EDAkEBPSEwaWgAAAoAAcAJgWAAAAEwAAAAAAAAASADISMCYAGnIrBpaAAACgAAgA5wuT"
    ))
    compare_video("paired-3.ivf",20)
    example("seek","paired-3.ivf")
    # libaom lookahead, explicit compound references and difference masks.
    (root/"explicit-pair.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAFAAAAAAAAABFAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATI1FAAiEDBB"
        "AABIAACNiz3ENarg7BW6opKnzvGQ7CKVFDb3LnLrGfS5a+Lnf5oXiDHKh3EzEiiPAAAAAQAAAAAAAAASADIuIQXw"
        "IAAAEaJQMEEAAElwBACXunfudibQB31Y0ptqjHpitFDbuAeh5KhADk9G4zIiKQLwQAAAUaKQMEEAAElwCgCXfcOn"
        "AL/Rl4Q8Dzt7cDvYDjIjKQFAgAAgUaLQMAAElwCgAF4EECU09GAWxNKDnusyCEdD1psyEjIB4gAAaKNGQAAASAAO"
        "AJzrYAUAAAACAAAAAAAAABIAGgG4GgAAAAMAAAAAAAAAEgAyFjIDJAcAQKNFwAAASAAKAKgyTlWHxIoVAAAABAAA"
        "AAAAAAASADIRMgQICuBAo0ZAAABIAA4ArfgFAAAABQAAAAAAAAASABoBqDEAAAAGAAAAAAAAABIAMhMpBEgC1DhR"
        "oigwAASAAOAAsvV5MhgyBiIFqOyjRfAEEAAEgACgALjj1nPPlPAVAAAABwAAAAAAAAASADIRMgcBCLD0o0ZAAABI"
        "AA4AumAFAAAACAAAAAAAAAASABoB+BgAAAAJAAAAAAAAABIAMhQyCSQO4FijRbAAAEgACgDGSnNTIBUAAAAKAAAA"
        "AAAAABIAMhEyCggL2IijRiAAAEgADgDBgBYAAAALAAAAAAAAABIAMhIyCwANeHCjRkAAAEgABADWH7B6AAAADAAA"
        "AAAAAAASADI3IQkwRryHEaJ4MAAElwBAAJVo1uEsS0aDsASJoElfut7R9vgfwsBWKziZ/nRRRGeUsL+yDWnPwDIe"
        "KQchBryGkaKIMAAEgQCgAHnckyHw7m/hTivByGHAMh0yDAENeYEjRiAAAElwCgAAVVEcKs2WaPPAwbvk0BQAAAAN"
        "AAAAAAAAABIAMhAyDRAHqYEjRkAAAEgADgDFBQAAAA4AAAAAAAAAEgAaAcgpAAAADwAAAAAAAAASADITKQgCBOyM"
        "kaLoMAAEgADgALfmhTIQMg8oCdmhI0ZAAABIAA4AwgUAAAAQAAAAAAAAABIAGgHYFQAAABEAAAAAAAAAEgAyETIR"
        "IQuhHSNGQAAASAAOALlYFgAAABIAAAAAAAAAEgAyEjISAAdxESNGQAAASAAEAOXG4BsAAAATAAAAAAAAABIAMhcy"
        "E5AHchCjRkAAAElwBABTs2sF901Q0A=="
    ))
    compare_video("explicit-pair.ivf",20)
    example("seek","explicit-pair.ivf")
    (root/"compound-motion.ivf").write_bytes(base64.b64decode(
        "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"
    ))
    compare_video("compound-motion.ivf",20)
    example("seek","compound-motion.ivf")
    # Single-tile AV1 restoration, including shared chroma on narrow palettes.
    (root/"wiener.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAAQAAAAAAAADXAQAAAAAAAAAAAAASAAoKAAAAA7T/d//mATLGAxAAtABN"
        "9wYWfdFU8EuNtLR7W12S7do7uouU+gjD4aVZ0ANnA1kYWX5J8NjyPpSlmP98NLrosSTSq38xhV6wXmKcdz+A8Gt1"
        "0fPwjUdJ2Ov04p1f48eoVVhzf93EV7f2QNhOaM9KuxHdJkKN8ibGnlzZYfAi7H7fxEU+BgOxjDUijLvhAunyPP5h"
        "QJg7GJpa2n2Sv72ACGNZDxXW9CqpAVPYT6DjAqpsDLLnW+mR4iNhtq4UVmyonoN0gvF7PzLjzlRhBV+87FQwQBpB"
        "xmGyYaNJ+LzvmDgI28CP6UwlfNN1L+C/u9aCw+AUoQDH4rGzx/qTRf3PffsRb+g4byE77UK/psQJrxX09iDVC9mv"
        "WlUkrRy8JXNoMQ6fnUxrVOOr4pPN8I4/YbjWsgdGI7TX3vxF/Bc5fJMj6xZ8Q9X83x2aTKd2rulFDj+eaZoYuLCg"
        "mwM9ptkPy/dJzBZG8/9aru5yXJDIba1OZ8tr6OOcK0TpSwtkjdGk7j5vQDP0qJN/ZPbxBm4T4GTqqGi/4TMmgTFp"
        "sj8x678hUp3yhjzTGJRQ6Dvq9KuuPj/dYOFr/FLNT6r8re1+fwQwqPRCKzYVfK9hEwHD0Vs="
    ))
    compare_video("wiener.ivf",1)
    example("seek","wiener.ivf")
    (root/"guided.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAAQAAAAAAAACHAAAAAAAAAAAAAAASAAoKAAAAA7T/d//mATJ3EACUAAAB"
        "IOZnQNjCO7Xzw/s34VKOjPpdh/fUyrFpFlYcsMn//b1Fm9bCZ9L5cM79hBQW3h0efh7h+88XCYEI0R2F+PwTSJpM"
        "Q2O0JXx+whOTJ7f3tcn+zgVn5tagHpJ4bbuJRNSpCPvcryvOiDs+OLf0SSRpmVw="
    ))
    compare_video("guided.ivf",1)
    example("seek","guided.ivf")
    (root/"narrow-palette.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAAQAAAAAAAAClBAAAAAAAAAAAAAASAAoKAAAAA7T/d//mATKUCRQAJQAD"
        "BEEEgQxlAJ5YrARgsLsr+Xd32Y/PJl3ta7l4ruEWbA+MUtPC4AEdaZ5Yl3g1uuzk3UNcAM3XovvHEx3P1rluPkat"
        "0U7IoH33BHS+yPXJJ2J2hduSwIhXD1LivNVDzdkraeQiN0Hbk8v8cVLkoCJjUXfu8micZUUgeuDq3vflRflTqfGN"
        "d6QlqJeFAVVplo77yK13G8MtIg6Ath9bssKUyOGOlkbJUrXGGc/CLsIyjxsBupXZrFgxRZUoKHTeRQ1Eegii6gJg"
        "awegdjqdoMpQlyoaUawHfEc5gcs+Uw0PaVktfyVLPTYF0iJaSuxQGl2P6CKzzswHhopTPv9au1T2KScsZ3L4kz8A"
        "E64Eu/Sg9KrEaSXD4xRLTeZMylVxnaETj5QHKfdZgSPNJuPAL9coUeh3VXq/Pp/kKJKvqF+gYyfhbO0CRUjsSrfY"
        "0PbcWU98cKiGQ/wJftmXIbmjI9ON5unZZ2DJGO+hdT9pusQJ0Czf9DhIyBq4Xhc56iEw7Hv4uE6ux93TOPJy9mr4"
        "yjp39myzpbU6c5uEdYgB5sk3Nh4RQgnf2i3LWhM09eLJARBk1L9XiLGFQI5ACU6bzcody7dq9ywlwViaG3/K+3UP"
        "nnptuBfAsc6FvsQg+F6i0tZP7+Sz5Rb/1Q/nrNQBB3TRIqO5jfhu5jgIn8714d3zXwcLrfBx4nj1sMuo6PQOvGQD"
        "uhSj7decNJcB6CYTqG+eFIB5F8ss8Xx1q4PFt6gGpGeFwf+qkAnSUV2npa3zhlBRaNcckYEhch+wrUr55GrFTPFH"
        "u9bHKmHVThl7cCVfzzdhB9D3aMq0aYG5qKLcu9Y9Uwpg9kkl0CKjsiQfpV2wGNBg+ngPNZ6sPZ5xCD6WRyvf/N1S"
        "31/N1q8UxXwjXYliFOVG8Lh3rfW8c/IYBmgzElXete0jrDOp71m9kqq81rVYlDl/PfmL5vKx/psbX0xUzULws9L8"
        "S04qCn0wAWXorIc7zQW3jyGmjCP3a0YYwrWutPYkw5dYkybH0Ns1uYu0NreSxE4EhI+X656meRxB4o8I8yoPwYQV"
        "CVAsdD+0JyeoLscMHqenPLWt+GTddnLeY+mA9AfbGhEQ+/3H6hDlK6jt94kg1UWHWaBDtmLgftj5eszaiGGZSwti"
        "U5t/ghvWyMdHcANBEKCQdKYERQcarLd41TLaXFG7Jt+BNcFWGEiU4NMhuya9+x+ukHdBwANTpZGgYCiifBLUdTj/"
        "trkIRwNujBZ4ktpPMooH+F/NdRYTc+K+UIr1uc6IXBEHl0QQeL7DbsidFQI6xZMF0mqdey7xcKLYKmBfzxoMviyS"
        "ClQNU72N439cBeDjQ0CJEQBeLIXi8l+3Y/9Nz89EZ5K3wzsza9ohdcRQDnmaeMGHLqzJtkuAip1ktJ2QltC2AJ3u"
        "UKdrUZ2GTUAqlB5l2p0NLlrqUd3TTeS/P4P6Uwbj+uibBvlnt9EMvtr3UGaOms9NTXqF4pAbXoAolIDLW7dUO5fP"
        "g3bDsmnbhdi3TAzauN9M74xLjcbiwBnYRTXIFEsGiv/fxOeUpGyXWBqhD5EK"
    ))
    compare_video("narrow-palette.ivf",1)
    example("seek","narrow-palette.ivf")
    # Chroma-from-luma uses samples from the full transform at the cropped bottom edge.
    (root/"edge-cfl.ivf").write_bytes(base64.b64decode(
        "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"
    ))
    compare_video("edge-cfl.ivf",1)
    example("seek","edge-cfl.ivf")

    # Sparse luma and chroma changes across three predicted pictures.
    # With libaom 3.12.1, blocks select both LAST and GOLDEN references.
    rng=random.Random(1008)
    frame=bytearray(rng.randbytes(28800))
    raw=bytearray(frame)
    for _ in range(3):
        for _ in range(60):
            frame[rng.randrange(len(frame))]=rng.randrange(256)
        raw.extend(frame)
    (root/"delta.yuv").write_bytes(raw)
    ff("-f","rawvideo","-pix_fmt","yuv420p","-s","160x120","-i","delta.yuv",
       "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
       "-cpu-used","6","delta.ivf")
    compare_video("delta.ivf",4)
    example("seek","delta.ivf")

    # Four libaom frames of random vertical bars scrolling left by
    # four pixels per frame, with replicated right-edge samples.
    (root/"scroll.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAADZAgAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATLIBRAAgAAA"
        "wVhmIMZK/AkQrc9/ipDRKtJPD1FLnSPnEBLEFlw9fFP6gdAwNpjYM5dzQAfgmlkWw9QXYw7LQdNLxsmbXqY7lpa8"
        "i7qx5DLG0j9nh2/9w0Zb+don3OF++lTmH/zJFSZK9iuCBHj4y4WzSpEPRKf2rgdusxirPfSRhEgZbE+VilIY0GSJ"
        "loBEt4o/sW96zZpnXYquJyqn0mNIgrI0qS6+EWyCaKGVtUfiMx6JaDq2oLMpEHCRmJKYzMBE+5KrDfI7uIg9jguT"
        "sy2z2A3oGa1larWGiRDiMTqv5q8pjrMaryfdfW9txvhmTjZbaxQDZ+XAn7nthzkTHIuHfaVhUzTld87xzGYktPRz"
        "Av90MdMDMTTER9gVWmWWs623wRYs5m3RY+T4KVVZt2MfWLHE/Rgg3FuoezRMDRUJaNwHqYqa4N28iFP2Qs4zLRgz"
        "+zN8PXCo9usy8mKmnY56zugTI4+GE16aKh6FooDhZ9NcYPji/5IzpyPMNGV+zBSnoVnw9t34nIqlDZIQwVQfQVhf"
        "MA91ADrQ+fApnUCP7ldwiBx50k20bE8jDsUVS6az0OBjJI1BuSCkIvoLuhKovtEYSnecS2bvBtBSQpeN4qgdiWVm"
        "PvZ4uwXfmNohWUDej9m4RQl4E8nbjRblEPfv+TZiGSI+5Eezcdeq8EJh6qwTTg9OA0i3kuC57Iae1G5B/GajlcTV"
        "05aqeuMy/XJ8TWNNrjFGz4yuR5jrB6Do+FwHj9+m41NckXJAZ7/Iqc5R/xkVs7XF9KYGX5PqRVTXSoOjWJ8xd58B"
        "9N6Jc54vVQtII9SLUImjt7532AZupUtBlk+DyTUqOSV43vPW6b11kJPls9YJJkhgbdDonjbrqDmgN4+KZIyBK1CM"
        "deRUDFZiTo17gXM9XmAV3fgQUK53ixJ7Rqi5IzJjS/4mE+X0bRcja5UMj4jW9WYVAAAAAQAAAAAAAAASADIRMAOA"
        "gAAARoAAQACXF8/1DEAUAAAAAgAAAAAAAAASADIQMATBAAIARoAAQACZ93JeCBIAAAADAAAAAAAAABIAMg4wBsIE"
        "BABGgABAAJ92fA=="
    ))
    compare_video("scroll.ivf",4)
    example("seek","scroll.ivf")

    # Three-pixel shifts of random vertical stripes exercise mixed
    # intra/inter blocks and odd chroma motion in libaom 3.12.1.
    rng=random.Random(110)
    planes=[bytes(rng.randrange(256) for _ in range(n)) for n in (160,80,80)]
    raw=bytearray()
    for j in range(4):
        for p,line in enumerate(planes):
            shift=(3*j+(p!=0))>>(p!=0)
            raw.extend((line[:1]*shift+line[:len(line)-shift])*(120>>(p!=0)))
    (root/"mixed.yuv").write_bytes(raw)
    ff("-f","rawvideo","-pix_fmt","yuv420p","-s","160x120","-i","mixed.yuv",
       "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
       "-cpu-used","6","mixed.ivf")
    compare_video("mixed.ivf",4)
    example("seek","mixed.ivf")

    # Diagonal motion over a noisy 64x64 picture. Includes a local
    # warp and a vector taken from another reference with libaom 3.12.1.
    rng=random.Random(102)
    raw=[bytearray() for _ in range(4)]
    for size in (64,32,32):
        plane=rng.randbytes(size*size)
        for j in range(4):
            shift=6*j if size==64 else 3*j
            raw[j].extend(plane[min(size-1,y+shift)*size+min(size-1,x+shift)]
                          for y in range(size) for x in range(size))
    (root/"diag.yuv").write_bytes(b"".join(raw))
    ff("-f","rawvideo","-pix_fmt","yuv420p","-s","64x64","-i","diag.yuv",
       "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
       "-cpu-used","6","diag.ivf")
    def check_small_av1(name,frames):
        expected=bytearray()
        for frame in frames:
            for i in range(4096):
                j=4096+(i//128)*32+(i%64)//2
                y=298*(frame[i]-16)+128
                u,v=frame[j]-128,frame[j+1024]-128
                expected.extend(max(0,min(255,x>>8)) for x in (y+409*v,y-100*u-208*v,y+516*u))
        assert example("rgb",name)==expected,name
        example("seek",name)
        print(name,"AV1 motion and seeking OK")

    check_small_av1("diag.ivf",raw)

    # libaom testsrc2, CRF 25, no lookahead. Temporal candidates precede
    # outer spatial neighbors when their weights tie in the last picture.
    (root/"motion-order.ivf").write_bytes(base64.b64decode(
        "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"
    ))
    motion=ff("-i","motion-order.ivf","-f","rawvideo","-")
    assert len(motion)==6144*4
    check_small_av1("motion-order.ivf",[motion[i:i+6144] for i in range(0,len(motion),6144)])

    # Synthetic color bars with shared chroma deltas, distinct U/V offsets
    # and a negative luma delta that clips to quantizer index zero.
    for case,encoded in enumerate((
        (
            "REtJRgAAIABBVjAxQABAABkAAAABAAAABAAAAAAAAAD7AAAAAAAAAAAAAAASAAoNAAAAAq//m18iBAQKCDLn"
            "ARQAI1BP0AACAC6A23E9ujiBwuj2dZwG+GwHvTyLV9iSLMZKKfE6eE+0RRwDmK8o5nz5GXetM5mgk9stmCX5"
            "Ipo2W4+xPda2st5kxmPakoGhPgdKG+6r29GKmyWe9MjvXG2uw193bGhZoPNn/IGoYy/fa8ROnqOn+SsEOh9c"
            "9VemtAY9pu1yMgjoxXuqUoP5qgZyfke6Rj73UFwg972idfW0K04BqX52BRa8mwqBwLhrwTrO9bzwzctpY3uJ"
            "6uVRMvPmrtKjRKAv62JQ96ZG+saN7otYzLJNGrT80hL/TZFENCUCYIkoPxcAAAABAAAAAAAAABIAMhMzAcBA"
            "AAAGukE/QAAJAACAAJdEFwAAAAIAAAAAAAAAEgAyEzMCYIABAAaoQT9AAAkAAIAAk0AXAAAAAwAAAAAAAAAS"
            "ADITMwNhAgIABqhBP0AACQAAgACPgA=="
        ),
        (
            "REtJRgAAIABBVjAxQABAABkAAAABAAAABAAAAAAAAAD8AAAAAAAAAAAAAAASAAoNAAAAAq//m18iBAQKKDLo"
            "ARQAI1+4Y+QAAIALoNtxPbo4gcLo9nWcBvhsB708i1fYkizGSinxOnhPtEUcA5ivKOZ8+Rl3rTOZoJPbLZgl"
            "+SKaNluPsT3WtrLeZMZj2pKBoT4HShvuq9vRipslnvTI71xtrsNfd2xoWaDzZ/yBqGMv32vETp6jp/krBDof"
            "XPVXprQGPabtcjII6MV7qlKD+aoGcn5HukY+91BcIPe9onX1tCtOAal+dgUWvJsKgcC4a8E6zvW88M3LaWN7"
            "ierlUTLz5q7So0SgL+tiUPemRvrGje6LWMyyTRq0/NIS/02RRDQlAmCJKD8YAAAAAQAAAAAAAAASADIUMwHA"
            "QAAABrp+4Y+QAAJAACAAl0QYAAAAAgAAAAAAAAASADIUMwJggAEABqh+4Y+QAAJAACAAk0AYAAAAAwAAAAAA"
            "AAASADIUMwNhAgIABqh+4Y+QAAJAACAAj4A="
        ),
        (
            "REtJRgAAIABBVjAxQABAABkAAAABAAAABAAAAAAAAAD8AAAAAAAAAAAAAAASAAoNAAAAAq//m18iBAQKKDLo"
            "ARQAI1gUNAgAAIALoNtxPbo4gcLo9nWcBvhsB708i1fYkizGSinxOnhPtEUcA5ivKOZ8+Rl3rTOZoJPbLZgl"
            "+SKaNluPsT3WtrLeZMZj2pKBoT4HShvuq9vRipslnvTI71xtrsNfd2xoWaDzZ/yBqGMv32vETp6jp/krBDof"
            "XPVXprQGPabtcjII6MV7qlKD+aoGcn5HukY+91BcIPe9onX1tCtOAal+dgUWvJsKgcC4a8E6zvW88M3LaWN7"
            "ierlUTLz5q7So0SgL+tiUPemRvrGje6LWMyyTRq0/NIS/02RRDQlAmCJKD8YAAAAAQAAAAAAAAASADIUMwHA"
            "QAAABrpgUNAgAAJAACAAl0QYAAAAAgAAAAAAAAASADIUMwJggAEABqhgUNAgAAJAACAAk0AYAAAAAwAAAAAA"
            "AAASADIUMwNhAgIABqhgUNAgAAJAACAAj4A="
        ),
    )):
        name=f"offsets-{case}.ivf"
        (root/name).write_bytes(base64.b64decode(encoded))
        samples=ff("-i",name,"-f","rawvideo","-")
        assert len(samples)==4*6144
        check_small_av1(name,[samples[i:i+6144] for i in range(0,len(samples),6144)])

    # Opposing translations with a weighted transition at each boundary.
    # The libaom 3.12.1 encodes exercise overlap, intra/inter blending,
    # independent interpolation filters and mixed-size neighbors.
    weights={2:[45,64],4:[39,50,59,64],8:[36,42,48,53,57,61,64,64],
             16:[34,37,40,43,46,49,52,54,56,58,60,61,64,64,64,64]}
    for case in (12,17,43):
        rng=random.Random(111+case)
        raw=[bytearray(),bytearray()]
        for p,n in enumerate((64,32,32)):
            plane=bytes(rng.randrange(80,146) for _ in range(n*n))
            raw[0].extend(plane)
            block=n//(2<<(case%3))
            mask=weights[block//2]
            dx=(2+case%5)<<(p==0)
            for y in range(n):
                for x in range(n):
                    a=plane[y*n+min(x+dx,n-1)]
                    b=plane[y*n+max(x-dx,0)]
                    if (x//block)%2==0:
                        a,b=b,a
                    m=mask[x%block] if x>=block and x%block<len(mask) else 64
                    raw[1].append((a*m+b*(64-m)+32)>>6)
        name=f"overlap-{case}.ivf"
        (root/"overlap.yuv").write_bytes(b"".join(raw))
        ff("-f","rawvideo","-pix_fmt","yuv420p","-s","64x64","-i","overlap.yuv",
           "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
           "-cpu-used",str(case%4),"-aom-params","enable-obmc=1:enable-global-motion=0",name)
        check_small_av1(name,raw)

    # Two independent libaom lossless GOPs (blue, yellow), five frames
    # each. The non-key frames use inherited CDFs and zero-motion skips.
    (root/"reuse.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4AAoAAAABAAAACgAAAAAAAAArAAAAAAAAAAAAAAASAAoKAAAAA7T/c2vkATIbEACAAAAA"
        "SxfEmyO1MhbAGQ8vuHnMzxnWiZ+AEwAAAAEAAAAAAAAAEgAyDzADwIAAAEaAAEAAmSaxahMAAAACAAAAAAAAABIA"
        "Mg8wBAEEAABGgABAAJ0NY8ASAAAAAwAAAAAAAAASADIOMAYCCIAARoAAQACfFnwTAAAABAAAAAAAAAASADIPMAnE"
        "DRAARoAAQACdDI0vKgAAAAUAAAAAAAAAEgAKCgAAAAO0/3Nr5AEyGhAAgAAAAEsPxgnWta8dSGhtL6zBVLRhqxmD"
        "EwAAAAYAAAAAAAAAEgAyDzADwIAAAEaAAEAAmSaxahMAAAAHAAAAAAAAABIAMg8wBAEEAABGgABAAJ0NY8ASAAAA"
        "CAAAAAAAAAASADIOMAYCCIAARoAAQACfFnwTAAAACQAAAAAAAAASADIPMAnEDRAARoAAQACdDI0v"
    ))
    for name in ("reuse.ivf","reuse.webm","reuse.mp4"):
        if name!="reuse.ivf":
            ff("-i","reuse.ivf","-c","copy",name)
        compare_video(name,10)
        example("seek",name)

    # Check both combined FRAME and separate FRAME_HEADER + TILE_GROUP OBUs.
    for groups in (1,4):
        name=f"tilegroups-{groups}.ivf"
        ff("-f","lavfi","-i","testsrc2=size=512x384:rate=4","-frames:v","2",
           "-c:v","libaom-av1","-g","1","-crf","0","-cpu-used","6","-tiles","2x2",
           "-aom-params",f"sb-size=128:num-tile-groups={groups}",name)
        example("seek",name)
        if groups==1:
            tiled=example("rgb",name)
            assert len(tiled)==512*384*3*2
        else:
            assert example("rgb",name)==tiled
    for name,options in [("tiled.webm",[]),("tiled.mkv",[]),("tiled.mp4",[]),
                         ("tiled-frag.mp4",["-movflags","frag_keyframe+empty_moov"])]:
        ff("-i","tilegroups-1.ivf","-c","copy",*options,name)
        assert example("rgb",name)==tiled
        example("seek",name)
    print("AV1 128x128 superblocks, four tiles, separate groups and container seeking OK")

    for name,opts in [("sample.ivf",["-slices","4"]),("sample.webm",["-deadline","realtime","-cpu-used","8"])]:
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25:d=1.2","-c:v","libvpx","-g","10","-b:v","250k",*opts,name)
        compare_video(name,30)
        example("seek",name)
    ff("-i","sample.ivf","-f","lavfi","-i","sine=duration=1.2","-c:v","copy","-c:a","libvorbis","av.webm")
    compare_video("av.webm",30)
    example("seek","av.webm")
    for name,opts in [("vp9.ivf",["-g","10"]),("vp9.webm",["-lossless","1"])]:
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25:d=1.2","-c:v","libvpx-vp9","-threads","1","-b:v","250k",*opts,name)
        compare_video(name,30)
        example("seek",name)
    # Two passes let libvpx insert hidden alternate reference frames.
    for step in ("1","2"):
        # Some versions of FFmpeg lose the end of the first pass with -frames:v.
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25:d=2.4",
           "-c:v","libvpx-vp9","-threads","1","-b:v","250k","-g","60",
           "-auto-alt-ref","1","-lag-in-frames","25","-pass",step,
           "-passlogfile","compound-pass",*(["-f","null","-"] if step=="1" else ["compound.ivf"]))
    compare_video("compound.ivf",60)
    example("seek","compound.ivf")
    # Keep the oracle in the encoded sampling grid and bit depth. Convert
    # to display bytes only after decoding, without resampling the chroma.
    for grid in ("420","422","444"):
        for depth in (8,10,12):
            if grid=="420" and depth==8:
                continue
            name=f"vp9-{grid}-{depth}.ivf"
            fmt=f"yuv{grid}p"+(f"{depth}le" if depth>8 else "")
            ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","20",
               "-pix_fmt",fmt,"-c:v","libvpx-vp9","-threads","1","-b:v","250k","-g","10",name)
            samples=ff("-i",name,"-pix_fmt",fmt,"-f","rawvideo","-")
            if depth>8:
                assert native(name)==samples,name
                example("seek",name)
                print(name,"20 matching pictures and indexed seeks")
                continue
            size=19200+2*{"420":4800,"422":9600,"444":19200}[grid]
            assert len(samples)==20*size
            raw=name+".y4m"
            (root/raw).write_bytes(f"YUV4MPEG2 W160 H120 F25:1 Ip A1:1 C{grid}\n".encode()+
                b"".join(b"FRAME\n"+samples[i:i+size] for i in range(0,len(samples),size)))
            assert example("rgb",name)==example("rgb",raw),name
            example("seek",name)
            print(name,"20 matching RGB frames and indexed seeks")
    for depth in (8,10,12):
        fmt="gbrp"+(f"{depth}le" if depth>8 else "")
        name=fmt+".webm"
        ff("-f","lavfi","-i","testsrc=s=160x120:r=25","-frames:v","12",
           "-pix_fmt",fmt,"-c:v","libvpx-vp9","-threads","1","-lossless","1",name)
        planes=ff("-i",name,"-pix_fmt",fmt,"-f","rawvideo","-")
        if depth>8:
            assert len(planes)==12*115200 and native(name)==planes,name
            example("seek",name)
            print(name,"12 matching lossless pictures and indexed seeks")
            continue
        expected=bytearray(12*57600)
        for frame in range(12):
            start=frame*57600
            for channel,offset in enumerate((38400,0,19200)):
                expected[start+channel:start+57600:3]=planes[start+offset:start+offset+19200]
        assert example("rgb",name)==expected,name
        example("seek",name)
        print(name,"12 matching lossless frames and indexed seeks")
    for flag in ("-frame-parallel","-error-resilient"):
        name=flag[1:]+".ivf"
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","30",
           "-c:v","libvpx-vp9","-threads","1","-b:v","250k","-g","15",
           flag,"0" if flag=="-frame-parallel" else "1",name)
        compare_video(name,30)
        example("seek",name)
    for mode in (1,2,3,4):
        name=f"segmented-{mode}.ivf"
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","20","-c:v","libvpx-vp9",
           "-threads","1","-b:v","250k","-aq-mode",str(mode),"-g","10",name)
        compare_video(name,20)
        example("seek",name)
    for name,pix in [("intra.hevc","yuv420p"),("ten.hevc","yuv420p10le")]:
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","8","-pix_fmt",pix,
           "-c:v","libx265","-x265-params","log-level=error:pools=none:wpp=0:keyint=1",name)
        compare_video(name,8)
        example("seek",name)
    for name in ["intra.mp4","intra.mkv"]:
        ff("-r","25","-i","intra.hevc","-c","copy",name)
        compare_video(name,8)
        example("seek",name)
    ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","30","-c:v","libx265",
       "-x265-params","log-level=error:pools=none:wpp=0:keyint=10:open-gop=0","inter.mp4")
    for name in ["inter.mp4","inter.mkv","inter.hevc"]:
        if name!="inter.mp4":
            ff("-i","inter.mp4","-c","copy",name)
        compare_video(name,30)
        example("seek",name)
    # Exercise the B-slice 4x4 significance context that differed in the
    # early H.265 table. Check both display order and random access.
    for name,opts in [("rect.mp4","amp=1:rect=1:rd=5"),("rect.hevc","rect=1:qp=40")]:
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","40","-c:v","libx265",
           "-x265-params","log-level=error:pools=none:wpp=0:"+opts,name)
        compare_video(name,40)
        example("seek",name)
    ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","8","-c:v","libx265",
       "-x265-params","log-level=error:pools=none:wpp=0:scaling-list=default","scaled.hevc")
    compare_video("scaled.hevc",8)
    example("seek","scaled.hevc")
    ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","8","-c:v","libx265",
       "-x265-params","log-level=error:pools=2:wpp=1:ctu=32:slices=2:crf=10","slices.hevc")
    compare_video("slices.hevc",8)
    example("seek","slices.hevc")
    # Synthetic 80x120 testsrc2 picture, packed twice as independent
    # 5x8 CTU tiles. The second slice starts at raster address 5.
    tiled=Path(__file__).parent/"fixtures"/"tiles.hevc.b64"
    (root/"tiles.hevc").write_bytes(base64.decodebytes(tiled.read_bytes()))
    compare_video("tiles.hevc",1)
    example("seek","tiles.hevc")
    # Same YCbCr samples, different transfer characteristics.
    (root/"gray.yuv").write_bytes(b"".join(v.to_bytes(2,"little") for v in [509]*256+[512]*128))
    for transfer,level in [("smpte2084",213),("arib-std-b67",189),("bt709",130)]:
        primaries="bt709" if transfer=="bt709" else "bt2020"
        matrix="bt709" if transfer=="bt709" else "bt2020nc"
        name=transfer+".264"
        ff("-f","rawvideo","-pix_fmt","yuv420p10le","-s","16x16","-i","gray.yuv",
           "-c:v","libx264","-qp","12","-x264-params",
           f"transfer={transfer}:colorprim={primaries}:colormatrix={matrix}","-f","h264",name)
        pixels=example("rgb",name)
        assert len(pixels)==768 and max(abs(p-level) for p in pixels)<=2, (transfer,pixels[:3])
        example("seek",name)
    # Force both fragmented and multi-object ASF packets.
    for codec in ("pcm_s16le","pcm_mulaw","mp2","mp3","ac3"):
        name=f"audio-{codec}.asf"
        ff("-f","lavfi","-i","sine=frequency=901:duration=2:sample_rate=48000",
           "-ac","2","-c:a",codec,"-packet_size","512",name)
        actual=array.array("f",example("pcm",name))
        ref=array.array("f",ff("-i",name,"-f","f32le","-"))
        assert len(actual)==len(ref)>180000,(name,len(actual),len(ref))
        rms=math.sqrt(sum((a-b)**2 for a,b in zip(actual,ref))/len(ref))
        assert rms<0.0001,(name,rms)
        example("seek",name)
    print("ASF fragmented and packed audio, PCM comparison and seek OK")
    # Fixed-size WMA Standard frames. Cross multiple indexed read windows
    # with two distinct channels, fragmented payloads and mono noise.
    fixed=[(1,8000,1),(1,22050,2),(1,44100,2),(2,22050,1),
                            (1,11025,1),(1,12000,2),(1,16000,1),(1,24000,2),(1,32000,2),(1,48000,1),
                            (2,11025,2),(2,12000,1),(2,16000,2),(2,24000,1),
                            (2,32000,2),(2,44100,2),(2,48000,1),(2,48000,2)]
    low=[(1,r,c,k) for r in (8000,11025,12000,16000,22050,24000,44100,48000)
         for c in (1,2) for k in (24,28)]+[(1,22050,2,32),(1,24000,2,40)]
    low.extend((1,32000,c,k) for c in (1,2) for k in (24,28,32,38,39,40,48,51,52,56))
    low.extend((2,r,c,k) for r in (8000,11025,12000,16000,22050,24000,32000,44100,48000)
               for c in (1,2) for k in (24,28))
    for version,rate,ch,k in [(v,r,c,128) for v,r,c in fixed]+low:
        name=f"audio-v{version}-{rate}-{ch}"+(f"-{k}" if k!=128 else "")
        source=(f"anoisesrc=seed=53:r={rate}:d=1.1:a=0.2" if ch==1 else
                f"aevalsrc=0.1*sin(2*PI*410*t)|0.12*sin(2*PI*620*t):s={rate}:d=1.1")
        ff("-f","lavfi","-i",source,"-c:a",f"wmav{version}","-b:a",f"{k}k",name+".wav")
        ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        actual=array.array("f",example("pcm",name+".wma"))
        ref=array.array("f",ff("-i",name+".wma","-f","f32le","-"))
        assert len(actual)==2*len(ref)//ch and len(ref)>rate//2
        assert max(abs(x-ref[i//2*ch+i%ch]) for i,x in enumerate(actual))<0.00002,name
        assert actual.tobytes()==example("pcm",name+".wav")
        example("seek",name+".wav",name+".wma")
    print("WMA Standard v1/v2 PCM, ASF fragments and indexed seeking OK")
    # Repeatable test for externally supplied reference PCM exports.
    for version in (1,2):
        encoded=f"audio-v{version}-44100-2.wma"
        reference=f"reference-v{version}.wav"
        ff("-i",encoded,"-c:a","pcm_s16le",reference)
        example("compare_pcm",encoded,reference)
        data=bytearray((root/reference).read_bytes())
        data[data.index(b"data")+8+12345*4+1]^=32
        (root/reference).write_bytes(data)
        exe=Path("target/release/examples")/("compare_pcm.exe" if os.name=="nt" else "compare_pcm")
        mismatch=sp.run([exe,root/encoded,root/reference],capture_output=True)
        assert mismatch.returncode and b"frame 12345, channel 1" in mismatch.stderr
    print("PCM reference comparison and mismatch location OK")
    # WMA1 below the test encoder's 24 kb/s floor. Use explicit LSP
    # indices, one active noise band and five run/level coefficients.
    for rate,kbps,ch,bands in [
        (8000,8,1,0),(8000,10,2,4),(8000,11,2,3),(8000,12,2,3),(8000,13,2,0),
        (11025,8,1,2),(12000,8,1,4),(12000,10,1,2),(16000,8,1,7),
        (16000,9,1,4),(16000,16,2,7),(16000,17,2,4),(22050,12,1,3),
        (22050,16,1,2),(24000,14,1,4),(24000,15,1,3),(24000,20,1,2),
        (32000,8,1,3),(32000,20,1,2),(44100,8,1,4),(48000,8,1,2),
        (48000,28,1,2),(48000,29,1,2)]:
        name=f"speech-rate-{rate}-{kbps}-{ch}"
        wave=bytearray((root/f"audio-v1-{rate}-1-24.wav").read_bytes())
        start=wave.index(b"data")+8
        n=512 if rate<=16000 else 1024 if rate<=32000 else 2048
        stride=kbps*125*n//rate
        wave[22]=ch
        wave[28:32]=(kbps*125).to_bytes(4,"little")
        wave[32:34]=stride.to_bytes(2,"little")
        wave[40]=0
        frames=bytearray()
        for j in range(10):
            packet=("1" if ch==1 else "010")+"0111100"
            if bands:
                packet+="1"+"0"*(bands-1)+"0101111"
            packet+="".join(format((j*(2*k+1)+k*k)%(1<<width),f"0{width}b")
                            for k,width in enumerate([3]+[4]*7+[3]*2))
            packet+="000"*5+("011110" if rate<32000 else "111101")
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        (root/(name+".wav")).write_bytes(wave)
        ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        ref=array.array("f",ff("-i",name+".wav","-f","f32le","-"))
        samples=array.array("f",example("pcm",name+".wma"))
        assert len(samples)==18*n and len(ref)==9*n*ch and max(ref)>0.001
        assert max(abs(x-ref[i//2*ch+i%ch]) for i,x in enumerate(samples))<0.00002,name
        example("seek",name+".wav",name+".wma")
    print("WMA1 low-rate noise boundaries and indexed seek OK")
    # Noise flags measured with low-rate WMA2 line spectral pairs.
    # The sample rate controls the grid, even when the noise cutoff
    # comes from a neighboring rate.
    from struct import pack
    # Adaptive speech. Cases 17–19 mix frame types, including fixed
    # speech, and seeks across both checkpoint boundaries.
    import random
    sustained_errors=[]
    transient_errors=[]
    for rate in [8000,11025,12000,16000,22050]:
        cases=[(m,False) for m in (range(3,20) if rate in (8000,16000) else [17,18,19])]
        if rate in (8000,16000):
            cases.extend((m,True) for m in (17,18,19))
        for mode,sustained in cases:
            rng=random.Random(714 if sustained else 123)
            stem=f"pitch-{rate}-{mode}"+("-sustained" if sustained else "")
            private=bytearray(46)
            wide=rate>=16000
            private[18:22]=pack("<I",4096 if wide else 0)
            groups="".join(f"{j//3:03b}" for j in range(17))
            private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
            fmt=pack("<HHIIHHH",10,1,rate,2400,144,16,46)+private
            span=(rate*185+5000)//10000-rate*25//10000
            pitch=span//2
            data=bytearray()
            for i in range(132 if mode>=17 else 9):
                bits=f"{i%16:04b}0000001"+"0"*11+"10"
                for j in range(3):
                    if mode<17:
                        m=mode
                    else:
                        m=rng.randrange(*{17:(8,17),18:(3,8),19:(3,17)}[mode])
                    blocks=(2 if m<5 else 4) if m<8 else 2<<((m-8)//3)
                    double=[0,2,5][(m-8)%3]
                    width=5-(blocks.bit_length()-1)
                    spectral=34 if wide else 24
                    # Vary just the low five bits to exercise pitch
                    # reinforcement without abrupt spectral changes.
                    index=(0x41ae3f^rng.getrandbits(5)) if sustained else rng.getrandbits(spectral)
                    bits+=f"{index:0{spectral}b}"
                    if mode>=17 and (i*3+j)%23==6:
                        bits+="01"+f"{20:08b}{32:06b}{87:08b}{32:06b}"
                        continue
                    bits+="11"*(m//3)+f"{m%3:02b}"
                    if m<8:
                        pitch=(pitch+rng.randrange(-8,9))%span if i%7 else rng.randrange(span)
                        n=(span-1).bit_length()
                        bits+=f"{pitch:0{n}b}"
                    for k in range(blocks):
                        if m>=8:
                            n=(5+(rate>=16000)) if k else (8+(rate>8000)+(rate>16000))
                            bits+=f"{rng.getrandbits(n):0{n}b}"
                        for track in range(5):
                            n=1+width*(1+(track<double))
                            bits+=f"{rng.getrandbits(n):0{n}b}"
                        bits+=f"{rng.randrange(128):07b}"
                data+=int(bits.ljust(1152,"0"),2).to_bytes(144,"big")
            body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
            (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
            raw=example("pcm",stem+".wav")
            if mode>=17:
                ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
                assert raw==example("pcm",stem+".wma")
                example("seek",stem+".wav",stem+".wma")
            actual=array.array("f",raw)[::2]
            ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
            assert len(actual)==len(ref)==(132 if mode>=17 else 9)*480
            err=[abs(a-max(-1,min(1,b))) for a,b in zip(actual,ref)]
            rms=math.sqrt(sum(x*x for x in err)/len(err))
            print(stem,"RMS error",rms)
            assert rms<0.00002 and max(ref)>0.01

            # Use the same pitch transitions and inserted fixed speech
            # to test enhancement and state recovery across checkpoints.
            if mode>=17 and rate in (8000,16000):
                for preset in ((0,11) if sustained else (0,5,10,11)):
                    flags=1|(preset<<2)|(64 if preset%2 else 0)|((9 if preset%3==2 else 0)<<7)
                    key=f"{stem}-post-{preset}"
                    if sustained:
                        flags &= ~0x780
                    wave=bytearray((root/(stem+".wav")).read_bytes())
                    wave[56:60]=pack("<I",flags|(4096 if wide else 0))
                    (root/(key+".wav")).write_bytes(wave)
                    actual=array.array("f",example("pcm",key+".wav"))[::2]
                    ref=array.array("f",ff("-i",key+".wav","-f","f32le","-"))
                    assert len(actual)==len(ref)==132*480
                    ref=[max(-1,min(1,b)) for b in ref]
                    ratio=math.sqrt(sum((a-b)**2 for a,b in zip(actual,ref))/sum(b*b for b in ref))
                    print(key,"relative RMS",ratio)
                    if sustained:
                        assert ratio<0.001,key
                        sustained_errors.append(ratio)
                    else:
                        assert ratio<0.002,key
                        transient_errors.append(ratio)
                    if preset==11 and mode==19:
                        check_modes(key+".wav","voice-adaptive","voice-fixed","voice-postfilter")
                        ff("-i",key+".wav","-c","copy","-packet_size","1024",key+".wma")
                        assert example("pcm",key+".wav")==example("pcm",key+".wma")
                        example("seek",key+".wav",key+".wma")

    assert len(sustained_errors)==12 and sum(sustained_errors)/12<0.0002
    assert len(transient_errors)==24 and sum(transient_errors)/24<0.0006

    # Type 2 uses 54 bits after pitch. Cycle through all 94 window offsets.
    window_errors={False:[],True:[]}
    for rate in [8000,11025,12000,16000,22050]:
        cases=["steady","vary","low","high","mixed"]
        enhanced=rate in (8000,16000,22050)
        for case,sustained in [(c,v) for c in cases for v in ([False,True] if enhanced else [False])]:
            rng=random.Random(987)
            stem=f"window-{rate}-{case}"+("-sustained" if sustained else "")
            private=bytearray(46)
            wide=rate>=16000
            private[18:22]=pack("<I",4096 if wide else 0)
            groups="".join(f"{j//3:03b}" for j in range(17))
            private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
            fmt=pack("<HHIIHHH",10,1,rate,2400,144,16,46)+private
            data=bytearray()
            first=rate*25//10000
            span=(rate*185+5000)//10000-first
            n=(span-1).bit_length()
            for i in range(132):
                bits=f"{i%16:04b}0000001"+"0"*11+"10"
                for j in range(3):
                    k=3*i+j
                    spectral=34 if wide else 24
                    index=(0x41ae3f^rng.getrandbits(5)) if sustained else rng.getrandbits(spectral)
                    bits+=f"{index:0{spectral}b}"
                    pitch=100 if case=="steady" else first+k%10 if case=="low" else 60+(k*3)%80
                    if case=="high":
                        pitch=first+span-1-(k%15)
                    if case=="mixed" and k%5==2:
                        bits+="01"+f"{20:08b}{32:06b}{87:08b}{32:06b}"
                        continue
                    off=(k*37)%94
                    prefix=f"{off:06b}" if off<54 else f"{54+(off-54)//4:06b}{(off-54)%4:02b}"
                    bits+="10"+f"{pitch-first:0{n}b}"+prefix
                    for block in range(2):
                        width=12 if block or off<54 else 10
                        bits+=f"{rng.getrandbits(width):0{width}b}"
                        bits+=f"{rng.randrange(4):04b}{rng.getrandbits(1):01b}{rng.randrange(64):07b}"
                data+=int(bits.ljust(1152,"0"),2).to_bytes(144,"big")
            body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
            (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
            raw=example("pcm",stem+".wav")
            ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
            assert raw==example("pcm",stem+".wma")
            example("seek",stem+".wav",stem+".wma")
            actual=array.array("f",raw)[::2]
            ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
            assert len(actual)==len(ref)==132*480
            err=[abs(a-max(-1,min(1,b))) for a,b in zip(actual,ref)]
            rms=math.sqrt(sum(x*x for x in err)/len(err))
            print(stem,"RMS error",rms)
            assert rms<0.00002 and max(ref)>0.01

            if enhanced:
                # Each type 2 entry contains both pulse blocks. The last
                # frame of a group cannot look ahead to the next entry.
                wave=bytearray((root/(stem+".wav")).read_bytes())
                for flags in (1,109):
                    wave[56]=flags
                    key=f"{stem}-post-{flags}"
                    (root/(key+".wav")).write_bytes(wave)
                    actual=array.array("f",example("pcm",key+".wav"))[::2]
                    ref=array.array("f",ff("-i",key+".wav","-f","f32le","-"))
                    assert len(actual)==len(ref)==132*480
                    ref=[max(-1,min(1,b)) for b in ref]
                    ratio=math.sqrt(sum((a-b)**2 for a,b in zip(actual,ref))/sum(b*b for b in ref))
                    print(key,"relative RMS",ratio)
                    assert ratio<0.002,key
                    window_errors[sustained].append(ratio)
                    if flags==109 and case=="mixed":
                        ff("-i",key+".wav","-c","copy","-packet_size","1024",key+".wma")
                        assert example("pcm",key+".wav")==example("pcm",key+".wma")
                        example("seek",key+".wav",key+".wma")
    for sustained,errors in window_errors.items():
        assert len(errors)==30 and sum(errors)/len(errors)<0.0006

    # Shared spectral indices. Exercise both interpolation tables and offsets.
    for flags in range(0,32768,4096):
        rng=random.Random(321)
        stem="residual-voice-"+str(flags)
        private=bytearray(46)
        private[18:22]=pack("<I",flags)
        groups="".join(f"{j//3:03b}" for j in range(17))
        private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
        rate=16000 if flags&4096 else 8000
        fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
        width=60 if flags&4096 else 48
        data=bytearray()
        for i in range(135):
            bits=f"{i%16:04b}1000001"+"0"*9+"10"+f"{rng.getrandbits(width):0{width}b}"
            for j in range(3):
                bits+="01"
                for k in (i*6+j*2,i*6+j*2+1):
                    bits+=f"{k*37%256:08b}{k*11%41:06b}"
            data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
        body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        raw=example("pcm",stem+".wav")
        assert raw==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)[::2]
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==len(ref)==135*480
        err=math.sqrt(sum((a-max(-1,min(1,b)))**2 for a,b in zip(actual,ref))/len(ref))
        print(stem,"RMS error",err,"peak",max(ref))
        assert err<0.00001 and max(ref)>0.01

    # WMA Voice fixed excitation. Vary both position and level within
    # a frame and change spectral indices at every frame boundary.
    for flags,group in [(0,0),(4096,0),(16384,5),(20480,5),(0,6),(0,7),(0xe007ee,7)]:
        stem=f"fixed-voice-{flags}-{group}"
        private=bytearray(46)
        private[18:22]=pack("<I",flags)
        mapping=[j//3 for j in range(17)]
        if group:
            mapping[1]=group
        groups="".join(f"{v:03b}" for v in mapping)
        private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
        rate=16000 if flags&4096 else 8000
        fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
        width=34 if flags&4096 else 24
        code=("11"*group+"00")[:14] if group else "01"
        data=bytearray()
        for i in range(135):
            bits=f"{i%16:04b}0000001"+"0"*9+"10"
            for j in range(3):
                index=((i*3+j)*1442695041)%(1<<width)
                bits+=f"{index:0{width}b}"+code
                for k in (i*6+j*2,i*6+j*2+1):
                    bits+=f"{k*37%256:08b}{k*11%64:06b}"
            data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
        body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        raw=example("pcm",stem+".wav")
        assert raw==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)[::2]
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==len(ref)==135*480
        err=math.sqrt(sum((a-max(-1,min(1,b)))**2 for a,b in zip(actual,ref))/len(ref))
        print(stem,"RMS error",err,"peak",max(ref))

        assert err<0.00002 and max(ref)>0.5

    # Compare postfiltered speech with a reference decode, and with
    # the same speech decoded without enhancement.
    post_errors=[]
    for wide in [False,True]:
        for preset in range(12):
            flags=1|(preset<<2)|(64 if preset%2 else 0)|((9 if preset%3==2 else 0)<<7)
            flags|=4096 if wide else 0
            stem=f"post-{flags}"
            private=bytearray(46)
            private[18:22]=pack("<I",flags)
            groups="".join(f"{j//3:03b}" for j in range(17))
            private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
            rate=16000 if wide else 8000
            fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
            width=34 if wide else 24
            data=bytearray()
            rng=random.Random(412)
            for i in range(131):
                bits=f"{i%16:04b}0000001"+"0"*9+"10"
                for j in range(3):
                    bits+=f"{rng.getrandbits(width):0{width}b}01"
                    for k in range(2):
                        bits+=f"{rng.getrandbits(8):08b}{rng.randrange(12,40):06b}"
                data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
            body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
            wave=bytearray(b"RIFF"+pack("<I",len(body))+body)
            (root/(stem+".wav")).write_bytes(wave)
            raw=example("pcm",stem+".wav")
            ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
            assert raw==example("pcm",stem+".wma")
            example("seek",stem+".wav",stem+".wma")
            actual=array.array("f",raw)[::2]
            ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
            wave[56]&=254
            (root/"dry.wav").write_bytes(wave)
            dry=array.array("f",example("pcm","dry.wav"))[::2]
            assert len(actual)==len(ref)==len(dry)==131*480
            def relative_error(signal):
                return math.sqrt(sum((a-b)**2 for a,b in zip(signal,ref))/sum(b*b for b in ref))
            err=relative_error(actual)
            baseline=relative_error(dry)
            print(stem,"relative RMS",round(err,5),"dry",round(baseline,5),"peak",round(max(ref),3))
            assert err<0.002 and err<baseline and max(ref)>0.01
            post_errors.append(err)
    assert len(post_errors)==24 and sum(post_errors)/len(post_errors)<0.0006

    check_modes("post-1.wma", "voice-fixed", "voice-postfilter")
    check_modes("dry.wav", "voice-fixed")
    # Variable lengths in a single packet, changing between speech and noise.
    # A noise frame has independent excitation. Compare the tail of each
    # speech run after that excitation has decayed.
    private=bytearray(46)
    groups="".join(f"{j//3:03b}" for j in range(17))
    private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
    fmt=pack("<HHIIHHH",10,1,8000,1000,60,16,46)+private
    noise=f"{0x555555:024b}00{40:08b}"
    speech=f"{0x555555:024b}01"+f"{237:08b}{37:06b}{121:08b}{32:06b}"
    data=bytearray()
    for i in range(75):
        bits=f"{i%16:04b}0000010"+"0"*9+"10"+noise+2*speech+"010"+3*speech
        data+=int(bits.ljust(480,"0"),2).to_bytes(60,"big")
    body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/"mixed-voice.wav").write_bytes(b"RIFF"+pack("<I",len(body))+body)
    ff("-i","mixed-voice.wav","-c","copy","-packet_size","1024","mixed-voice.wma")
    raw=example("pcm","mixed-voice.wav")
    assert raw==example("pcm","mixed-voice.wma")
    example("seek","mixed-voice.wav","mixed-voice.wma")
    actual=array.array("f",raw)[::2]
    ref=array.array("f",ff("-i","mixed-voice.wav","-f","f32le","-"))
    assert len(actual)==len(ref)==75*960
    error=max(abs(a-b) for i,(a,b) in enumerate(zip(actual,ref)) if i%960>=800)
    print("mixed speech tail error",error)
    assert error<0.00001

    # WMA Voice comfort noise. Compare the actual excitation sequence
    # with and without enhancement, plus energy and autocorrelation.
    for vi,(idx,gain,flags,keep) in enumerate([
            (0,0,0,480),(0x555555,64,0,480),(0xabcdef,100,16384,480),
            (0x201030,180,0,480),(0x040305,230,0,480),(101,101,0,479),
            (0,64,4096,480),(0x355555555,114,4096,480),
            (0x123456789,134,20480,480),(0xabcdef12,73,4096,321),
            (0x3b4567890,100,4096,480),
            (0x555555,64,109,480),(0x355555555,114,4096|109,480)]):
        stem="comfort"+str(vi)
        private=bytearray(46)
        private[18:22]=pack("<I",flags)
        group=vi%6
        mapping=[j//3 for j in range(17)]
        mapping[0],mapping[3*group]=group,0
        groups="".join(f"{v:03b}" for v in mapping)
        private[22:29]=int(groups.ljust(56,"0"),2).to_bytes(7,"big")
        rate=16000 if flags&4096 else 8000
        fmt=pack("<HHIIHHH",10,1,rate,rate//8,60,16,46)+private
        header="10" if keep==480 else f"11{keep:012b}"
        width=34 if flags&4096 else 24
        noise_code="11"*group+"00"
        payload=header+3*f"{idx:0{width}b}{noise_code}{gain:08b}"
        data=b"".join(int((f"{i%16:04b}0000001"+"0"*9+payload).ljust(480,"0"),2)
                      .to_bytes(60,"big") for i in range(135))
        body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        raw=example("pcm",stem+".wav")
        assert raw==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==270*keep and len(ref)==135*keep
        assert actual[::2]==actual[1::2]
        if flags&1:
            # The same noise excitation should be independent of speech
            # strength and tilt, including with the high-pass stage active.
            wave=bytearray((root/(stem+".wav")).read_bytes())
            for hp in (0,9<<7):
                for preset in (1,109):
                    wave[56:60]=pack("<I",(flags&4096)|hp|preset)
                    (root/"noise-preset.wav").write_bytes(wave)
                    pair=(example("pcm","noise-preset.wav"),
                          ff("-i","noise-preset.wav","-f","f32le","-"))
                    if preset==1:
                        baseline=pair
                    else:
                        assert pair==baseline
                if hp==0:
                    plain=baseline
                else:
                    assert all(a!=b for a,b in zip(plain,baseline))
        delta=sum((a-b)**2 for a,b in zip(actual[::2],ref,strict=True))
        relative=math.sqrt(delta/sum(x*x for x in ref))
        print(stem,"noise waveform relative error",relative)
        assert relative<0.0001
        def spectrum(x):
            energy=sum(a*a for a in x)
            return math.sqrt(energy/len(x)),[sum(a*b for a,b in zip(x,x[k:]))/energy
                                             for k in (1,2,3,5,10,20,46,56,78,119)]
        level,corr=spectrum(actual[::2])
        expected,shape=spectrum(ref)
        error=max(abs(a-b) for a,b in zip(corr,shape))
        print(stem,"level ratio",level/expected,"correlation error",error)
        assert abs(level/expected-1)<0.05 and error<0.065
        if keep==480:
            # A fresh position is selected every 160 samples. Compare
            # frame-to-frame variation independently of overall level.
            def variation(signal,rms):
                levels=[math.sqrt(sum(a*a for a in signal[i:i+160])/160)/rms
                        for i in range(0,len(signal),160)]
                mean=sum(levels)/len(levels)
                return math.sqrt(sum((v-mean)**2 for v in levels)/len(levels))
            difference=abs(variation(actual[::2],level)-variation(ref,expected))
            print(stem,"frame RMS variation error",difference)
            assert difference<0.035

    check_modes("comfort0.wma", "voice-noise")
    for rate,kbps,ch,bands in [
            (8000,8,1,0),(8000,10,2,4),(8000,11,2,3),(8000,13,2,0),
            (11025,8,1,2),(12000,8,1,3),(16000,8,1,7),(16000,9,1,4),
            (16000,16,2,7),(16000,17,2,4),(22050,12,1,3),(22050,16,1,2),
            (24000,14,1,3),(24000,18,1,2),(32000,8,1,2),(32000,20,1,2),
            (44100,8,1,4),(48000,8,1,3),(48000,28,1,3)]:
        name=f"low-v2-{rate}-{kbps}-{ch}"
        n=512 if rate<=16000 else 1024 if rate==22050 else 2048
        stride=kbps*125*n//rate
        fmt=pack("<HHIIHHH",0x161,ch,rate,kbps*125,stride,16,10)+bytes(10)
        frames=bytearray()
        for j in range(10):
            packet=("1" if ch==1 else "010")+"0111100"
            if bands:
                packet+="1"+"0"*(bands-1)+"0101111"
            packet+="".join(format((j*(2*k+1)+k*k)%(1<<width),f"0{width}b")
                            for k,width in enumerate([3]+[4]*7+[3]*2))
            packet+="000"*5+("011110" if rate<32000 else "111101")
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(frames))+frames
        (root/(name+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",ff("-i",name+".wav","-f","f32le","-"))
        samples=array.array("f",example("pcm",name+".wav"))
        assert len(samples)==18*n and len(ref)==9*n*ch and max(ref)>0.00001
        assert max(abs(x-ref[i//2*ch+i%ch]) for i,x in enumerate(samples))<0.000002,name
        ff("-i",name+".wav","-c","copy",name+".wma")
        assert example("pcm",name+".wma")==samples.tobytes()
        example("seek",name+".wav",name+".wma")
    print("WMA2 low-rate noise substitution and indexed seeks OK")
    # Cross the seek checkpoint with three window sizes at 8 kHz.
    for kb,ch in [(8,1),(12,1),(16,1),(20,1),(13,2),(23,2)]:
        name=f"speech-variable-{kb}"
        wave=bytearray((root/"audio-v1-8000-1-24.wav").read_bytes())
        start=wave.index(b"data")+8
        wave[22]=ch
        stride=kb*8
        wave[28:32]=(kb*125).to_bytes(4,"little")
        wave[32:34]=stride.to_bytes(2,"little")
        wave[40]=12
        sequence=[0,1,2,1,0]*27
        sizes=[s for s in sequence for _ in range(1<<s)]+[0]
        frames=bytearray()
        pos=0
        for shift in sequence:
            packet="0000" if pos==0 else ""
            for sub in range(1<<shift):
                packet+=f"{sizes[pos+1]:02b}"+("1" if ch==1 else "011")+"0110000"
                if shift:
                    packet+="1" if sub==0 else "0"
                if sub==0:
                    packet+=ch*"".join(format(pos%8,f"0{width}b") for width in [3]+[4]*7+[3]*2)
                for channel in range(ch):
                    packet+=("000" if channel==0 else "001")*12+"011110"
                    if ch==2:
                        packet+="0"*(-len(packet)%8)
                pos+=1
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        (root/(name+".wav")).write_bytes(wave)
        ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        ref=array.array("f",ff("-i",name+".wav","-f","f32le","-"))
        samples=array.array("f",example("pcm",name+".wma"))
        assert len(samples)==2*len(ref)//ch==2*134*512 and max(ref)>0.001
        assert max(abs(x-ref[i//2*ch+i%ch]) for i,x in enumerate(samples))<0.000002,name
        assert samples.tobytes()==example("pcm",name+".wav")
        example("seek",name+".wav",name+".wma")
    print("WMA1 low-rate mixed windows and indexed seek OK")
    def check_wma1_split(stem,fmt,full,packets,sizes,width,raw,group):
        # Start the last frame of each group just before a packet boundary.
        # Vary the break inside the window codes, gain and exponents.
        rate=int.from_bytes(fmt[4:8],"little")
        avg=int.from_bytes(fmt[8:12],"little")
        offset_bits=((avg*full+rate//2)//rate).bit_length()+4
        records=[]
        for i in range(0,len(packets),group):
            prefix="" if i==0 else f"{sizes[i-1]:0{width}b}{sizes[i]:0{width}b}"
            data=prefix+"".join(packets[i:i+group])
            tail=packets[i+group-1]
            cut=len(data)-len(tail)+min(len(tail)-1,[1,3,7,17,39][(i//group)%5])
            records.append((data[:cut],data[cut:]))
        stride=int.from_bytes(fmt[12:14],"little")*group
        capacity=stride*8-8-offset_bits
        data=bytearray()
        carry=""
        for i,(head,rest) in enumerate(records+[("0","")]):
            length=capacity-len(head)
            assert len(carry)<=length<1<<offset_bits
            count=group if i<len(records) else 1
            packet=f"{i%16:04b}{count:04b}{length:0{offset_bits}b}"+carry.ljust(length,"0")+head
            data+=int(packet,2).to_bytes(stride,"big")
            carry=rest
        split=bytearray(fmt)
        split[12:14]=pack("<H",stride)
        split[20]|=2
        body=b"WAVEfmt "+pack("<I",len(split))+split+b"data"+pack("<I",len(data))+data
        name=stem+f"-split-{group}"
        (root/(name+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        assert raw==example("pcm",name+".wav")==example("pcm",name+".wma"),name
        example("seek",name+".wav",name+".wma")
    # Measured WMA1 alternate VLC layout. Each row specifies the full
    # frame size, full-frame noise flags, and exponent delta counts for
    # successively shorter transforms. Mix the sizes to disambiguate
    # packets which can be parsed under both layouts in isolation.
    for rate,full,noise,deltas in [
            (8000,512,0,[113,63,31]),(11025,512,2,[115,63,31]),
            (12000,512,2,[115,63,31]),(16000,512,4,[117,63,31]),
            (22050,1024,0,[126,101,63,31]),(24000,1024,2,[126,101,63,31]),
            (32000,1024,1,[126,101,63,31]),(44100,2048,0,[126,101,76,51,26]),
            (48000,2048,1,[126,101,76,51,26])]:
        stem=f"alternate-vlc-{rate}"
        stride=round(full*32000/rate)
        width=3 if full==2048 else 2
        fmt=pack("<HHIIHHHHH",0x160,1,rate,32000,stride,16,4,0,13)
        pattern=list(range(len(deltas)))+[1,0]
        # At 44.1 kHz both one- and two-frame reservoir packets exceed
        # the 256-packet startup budget before any channel is active.
        lead=514 if rate==44100 else 40 if rate==16000 else 0
        # At 44.1 kHz the first 32 audible frames fit both layouts.
        # The ordinary grid interprets 102 zero deltas as 34 coefficients.
        flat=32 if rate==44100 else 0
        sequence=[0]*(lead+flat)+pattern*(24 if rate in (16000,44100,48000) else 4)
        packets=[]
        data=bytearray()
        for i,k in enumerate(sequence):
            size=f"{k:0{width}b}"
            packet=size*2 if i==0 else ""
            for j in range(1<<k):
                nxt=k if j+1<(1<<k) else sequence[(i+1)%len(sequence)]
                if i<lead:
                    packet+=f"{nxt:0{width}b}"+"0"
                    continue
                packet+=f"{nxt:0{width}b}"+"1"+f"{46+i%7:07b}"
                if k==0:
                    packet+="0"*noise
                else:
                    if j%2:
                        packet+="0"+("000" if (i+j)%2 else "001")*40+"011110"
                        continue
                    packet+="1"
                if i<lead+flat:
                    packet+="01010"+"0"*deltas[k]
                else:
                    step=(7*i+13*j)%deltas[k]
                    packet+="01010"+"0"*step+"1010"+"0"*(deltas[k]-1-step)
                packet+=("000" if (i+j)%2 else "001")*40+"011110"
            packets.append(packet)
            data+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        raw=example("pcm",stem+".wav")
        assert raw==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        actual=array.array("f",raw)[::2]
        ref=array.array("f",ff("-i",stem+".wav","-af","asetpts=N/SR/TB","-f","f32le","-"))
        assert len(actual)==len(ref)==(len(sequence)-1)*full
        error=max(abs(a-b) for a,b in zip(actual,ref))
        print(stem,"peak error",error,"signal",max(ref))
        assert error<0.000001 and max(ref)>0.01
        for group in (1,2):
            check_wma1_split(stem,fmt,full,packets,sequence,width,raw,group)
    check_modes(stem+"-split-2.wma", "wma1-short-vlc", "wma1-alternate-vlc", "wma1-compact-noise")
    # WMA1 LSP short blocks can omit the high-band flags and stop the
    # dither sequence early. Full-size blocks still use the normal grid.
    for rate,full,flags in [(11025,512,2),(12000,512,2),(16000,512,4),
                            (24000,1024,2),(32000,1024,1),(48000,2048,1)]:
        stride=round(full*16000/rate)
        width=3 if full==2048 else 2
        fmt=pack("<HHIIHHHHH",0x160,1,rate,16000,stride,16,4,0,20 if width==3 else 12)
        for shift in range(1,full.bit_length()-7):
            stem=f"compact-noise-{rate}-{shift}"
            size=f"{shift:0{width}b}"
            silent=(size+"0")*(1<<shift)
            # Delay the first useful layout evidence past packet 16.
            lead=255 if rate==16000 and shift==1 else 40 if rate==12000 and shift==1 else 2
            packets=[size*2+silent]+[silent]*(lead-1)
            sizes=[shift]*lead
            for i in range(65 if shift==1 else 7):
                lsp="".join(format((i*(2*j+1)+j*j)%(1<<w),f"0{w}b")
                            for j,w in enumerate([3]+[4]*7+[3]*2))
                block=size+"10101000"+"1"+lsp+"000"*8+"011110"
                short=block+(size+"0")*((1<<shift)-1)
                sizes.extend([shift,0 if i%5==2 else shift])
                if i%5==2:
                    # Signal a full block next, then return to short windows.
                    packets.extend([short[:-width-1]+"0"*(width+1),
                                    size+"10101000"+"0"*flags+lsp+"000"*8+"011110"])
                else:
                    packets.extend([short,silent])
            data=b"".join(int(p.ljust(stride*8,"0"),2).to_bytes(stride,"big") for p in packets)
            body=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
            (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(body))+body)
            ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
            raw=example("pcm",stem+".wav")
            assert raw==example("pcm",stem+".wma")
            example("seek",stem+".wav",stem+".wma")
            actual=array.array("f",raw)[::2]
            ref=array.array("f",ff("-i",stem+".wav","-af","asetpts=N/SR/TB","-f","f32le","-"))
            assert len(actual)==len(ref)==(len(packets)-1)*full
            error=max(abs(a-b) for a,b in zip(actual,ref))
            print(stem,"peak error",error,"signal",max(ref))
            assert max(ref)>0.00001 and error<0.000002
            check_wma1_split(stem,fmt,full,packets,sizes,width,raw,1)
    check_modes(stem+"-split-1.wma", "wma1-short-lsp", "wma1-compact-noise")
    # Exercise WMA1 normalization with a selected noise band at 75% of Nyquist.
    wave=bytearray((root/"audio-v1-48000-1.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    packet="10101000"+"1"+"1011010"+"01010"+"0"*24+"011110"
    wave[start+2*stride:start+3*stride]=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    (root/"wma1-band.wav").write_bytes(wave)
    expected=array.array("f",ff("-i","wma1-band.wav","-f","f32le","-"))
    actual=array.array("f",example("pcm","wma1-band.wav"))
    assert len(actual)==2*len(expected)
    assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002
    # A nonzero high-band gain distinguishes the exact 60% cutoff
    # from other cutoffs that use the same number of flags.
    wave=bytearray((root/"audio-v1-32000-1-24.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    packet="10101000"+"10"+"1011010"+"01010"+"0"*24+"011110110"
    wave[start+2*stride:start+3*stride]=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    (root/"wma1-band32.wav").write_bytes(wave)
    expected=array.array("f",ff("-i","wma1-band32.wav","-f","f32le","-"))
    actual=array.array("f",example("pcm","wma1-band32.wav"))
    assert len(actual)==2*len(expected)
    assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002
    # Line spectral pairs. Feed all ten indices, varying the envelope
    # independently of the coefficients. Also select a noise band at 16 kHz.
    for version in (1,2):
        for rate in (16000,44100):
            stem=f"lsp-{version}-{rate}"
            ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
               "-c:a",f"wmav{version}","-b:a","128k",stem+"-base.wav")
            wave=bytearray((root/(stem+"-base.wav")).read_bytes())
            start=wave.index(b"data")+8
            stride=int.from_bytes(wave[32:34],"little")
            wave[40 if version==1 else 42]=0
            frames=bytearray()
            for i in range(40):
                indices="".join(format((i*(2*j+1)+j*j)%(1<<width),f"0{width}b")
                                for j,width in enumerate([3]+[4]*7+[3]*2))
                noise=("1000"+"0101111" if i%2 else "0000") if rate==16000 else ""
                packet="10111100"+noise+indices+"000"*120+"011110"
                frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            wave[start:]=frames
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            (root/(stem+".wav")).write_bytes(wave)
            ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
            expected=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",example("pcm",stem+".wma"))
            assert len(actual)==2*len(expected) and max(expected)>0.00001
            assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002,stem
            example("seek",stem+".wav",stem+".wma")
            # No private header means fixed LSP windows without a reservoir.
            for length in (16,18):
                basic=wave[:20+length]+wave[20+int.from_bytes(wave[16:20],"little"):]
                basic[16:20]=length.to_bytes(4,"little")
                if length==18:
                    basic[36:38]=bytes(2)
                basic[4:8]=(len(basic)-8).to_bytes(4,"little")
                name=f"{stem}-{length}"
                (root/(name+".wav")).write_bytes(basic)
                ff("-i",name+".wav","-c","copy",name+".wma")
                for ext in (".wav",".wma"):
                    pcm=array.array("f",ff("-i",name+ext,"-f","f32le","-"))
                    assert pcm==expected and example("pcm",name+ext)==actual.tobytes(),name
                example("seek",name+".wav",name+".wma")
            if rate!=44100:
                continue
            # The short-block LSP curve uses the full-frame frequency grid.
            # Alternate new envelopes with reuse through the smallest windows.
            wave[40 if version==1 else 42]=20
            sequence=[0,1,2,3,4,1,0]*4
            sizes=[s for s in sequence for _ in range(1<<s)]+[0]
            frames=bytearray()
            pos=0
            for shift in sequence:
                packet="000000" if pos==0 else ""
                for sub in range(1<<shift):
                    packet+=f"{sizes[pos+1]:03b}"+"10110000"
                    if shift:
                        packet+="1" if sub==0 else "0"
                    if sub==0:
                        packet+="".join(format(pos%8,f"0{width}b") for width in [3]+[4]*7+[3]*2)
                    packet+="000"*32+"011110"
                    pos+=1
                frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            wave[start:]=frames
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            stem+="-short"
            (root/(stem+".wav")).write_bytes(wave)
            ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
            expected=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",example("pcm",stem+".wma"))
            assert len(actual)==2*len(expected) and max(expected)>0.00001
            assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.000002,stem
            example("seek",stem+".wav",stem+".wma")
            # Flags 12 and 20 both reach the 128-sample minimum at
            # this bitrate. Check the whole hierarchy against FFmpeg.
            wave[40 if version==1 else 42]=12
            name=stem+"-12.wav"
            (root/name).write_bytes(wave)
            assert ff("-i",name,"-f","f32le","-")==expected.tobytes()
            assert example("pcm",name)==actual.tobytes()
            example("seek",name)
    print("WMA1 and WMA2 line spectral pairs and indexed seeks OK")
    # WMA1 uses single-bin band boundaries. Check the first boundary
    # directly using the cosine sum, independent of the FFT implementation.
    for shift in (1,2,3,4):
        n=2048>>shift
        stem=f"v1-vlc-{n}"
        wave=bytearray((root/"lsp-1-44100-base.wav").read_bytes())
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[40]=13 if shift==4 else 5
        frames=bytearray()
        size=format(shift,"03b" if shift==4 else "02b")
        for i in range(8):
            packet=size*2 if i==0 else ""
            for block in range(1<<shift):
                packet+=size+"1"+"0111011"
                # At 128 samples three adjacent band boundaries coincide.
                packet+=("1"+"01010"+"1010"+"0"*(20 if n==128 else 23)) if block==0 else "0"
                packet+="000"*6+"011110"
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (root/(stem+".wav")).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        pcm=array.array("f",example("pcm",stem+".wav"))
        assert len(pcm)==7*2048*2 and pcm.tobytes()==example("pcm",stem+".wma")
        edge={1024:5,512:2,256:1,128:1}[n]
        def sample(t):
            phase=math.pi*(t+0.5)/n
            value=sum((10**(-1/16) if j<edge else 1)*math.cos((phase+math.pi/2)*(j+3.5))
                      for j in range(6))
            return value*math.sin(phase/2)*1000*math.sqrt(2/n)/32768
        period=[sample(i)+sample(i+n) for i in range(n)]
        assert max(abs(x-period[(i-1024+n//2)%n]) for i,x in enumerate(pcm[::2][:6*2048]))<1e-7
        example("seek",stem+".wav",stem+".wma")
    print("WMA1 variable VLC blocks and direct IMDCT comparison OK")
    # Change size twice within a packet, reusing the first envelope across
    # both transitions. The first band covers 5/1024 or 2/512 of the grid.
    for sizes in ((1024,512,512),(512,1024,512)):
        stem=f"v1-transition-{sizes[0]}"
        wave=bytearray((root/"lsp-1-44100-base.wav").read_bytes())
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[40]=5
        frames=bytearray()
        indices=["01" if n==1024 else "10" for n in sizes]
        split_frames=[]
        for i in range(132):
            packet=indices[-1]+indices[0] if i==0 else ""
            for j in range(3):
                packet+=indices[(j+1)%3]+"10111011"
                packet+=("1010101010"+"0"*23) if j==0 and i==0 else "0"
                packet+="000"*6+"011110"
            split_frames.append((indices[-1]+indices[0] if i else "")+packet)
            frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        wave[start:]=frames
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (root/(stem+".wav")).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        period=[0.]*2048
        for j,n in enumerate(sizes):
            edge=(5 if sizes[0]==1024 else 2)*n/sizes[0]
            center=1024+sum(sizes[:j])+n//2
            for t in range(-n,n):
                width=min(n,sizes[j-1 if t<0 else (j+1)%3])
                ramp=max(0.,min(1.,(n+width-abs(2*t+1))/(2*width)))
                phase=math.pi*(1.5+(t+0.5)/n)
                value=sum((10**(-1/16) if k<edge else 1)*math.cos(phase*(k+3.5))
                          for k in range(6))
                period[(center+t)%2048]+=value*math.sin(math.pi*ramp/2)*1000*math.sqrt(2/n)/32768
        pcm=array.array("f",example("pcm",stem+".wav"))
        assert len(pcm)==131*2048*2 and pcm.tobytes()==example("pcm",stem+".wma")
        assert max(abs(x-period[i%2048]) for i,x in enumerate(pcm[::2][:-2048]))<1e-7
        example("seek",stem+".wav",stem+".wma")
        # Split inside each of the three size indices, the gain, the
        # first exponent and the coefficient payload. Checkpoint 128
        # must still use the envelope from the very first packet.
        wave[40]=7
        for prefix in (1,3,5,13,18,52):
            carry=8*stride-22-prefix
            output=bytearray()
            tail="0"*carry
            for i,frame in enumerate(split_frames+["0"*prefix]):
                packet=f"{i%16:04b}0001{carry:014b}"+tail+frame[:prefix]
                output+=int(packet,2).to_bytes(stride,"big")
                tail=frame[prefix:].ljust(carry,"0")
            wave[start:]=output+bytes(len(output)%2)
            wave[start-4:start]=len(output).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            name=f"{stem}-split-{prefix}"
            (root/(name+".wav")).write_bytes(wave)
            ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
            assert pcm.tobytes()==example("pcm",name+".wav")==example("pcm",name+".wma")
            example("seek",name+".wav",name+".wma")
    print("WMA1 mixed windows across split packets and checkpoint seeks OK")
    # Isolate one WMA1 short transform between silent blocks. Compare
    # dither and a replaced band against a direct cosine sum, including
    # the three omitted coefficients and the high-frequency tail.
    for shift in (1,2):
        n=512>>shift
        stem=f"noise-v1-{n}"
        wave=bytearray((root/"audio-v1-16000-1.wav").read_bytes())
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[40]=5
        size=f"{shift:02b}"
        silence=(size+"0")*(1<<shift)
        # 22 bands, flags at 4, 4.4, 5.3 and 6.4 kHz.
        active=size+"10101000"+"1000"+"0111011"+"1"+"01010"+"0"*21+"011110"
        packet=active+(size+"0")*((1<<shift)-1)
        frames=[size*2+silence,silence,packet,silence,silence]
        wave[start:]=b"".join(int(p.ljust(stride*8,"0"),2).to_bytes(stride,"big") for p in frames)
        wave[start-4:start]=len(wave[start:]).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (root/(stem+".wav")).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        pcm=array.array("f",example("pcm",stem+".wav"))
        assert len(pcm)==4096 and pcm.tobytes()==example("pcm",stem+".wma")
        seed=1
        spectrum=[]
        for j in range(n):
            seed=(314159*seed+1)%2**32
            value=-(seed if seed<2**31 else seed-2**32)*math.sqrt(3)/2**31
            gain=100 if n//2<=j<round(n*0.55) else 0.02*10**(41/20)
            spectrum.append(value*gain*math.sqrt(2/n)/32768)
        for t in range(2*n):
            phase=math.pi*(t+0.5)/n
            expected=math.sin(phase/2)*sum(v*math.cos((phase+math.pi/2)*(j+0.5))
                                          for j,v in enumerate(spectrum))
            assert abs(pcm[512-n+2*t]-expected)<1e-8,(n,t,pcm[512-n+2*t],expected)
        example("seek",stem+".wav",stem+".wma")
    print("WMA1 short-block noise and direct IMDCT comparison OK")
    # Match the transform length and noise cutoff at two different rates.
    # Step the envelope at 100 Hz in the control and 200 Hz in the short
    # block so both change at the same bin. Alternate no substitution and
    # complete substitution with equal gains (0011 encodes a zero delta).
    for rate,n,kbps,bands,control_flags,short_flags in [
            (16000,512,16,22,4,3),(24000,1024,128,23,2,1)]:
        stem=f"legacy-noise-{rate*2}"
        ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
           "-c:a","wmav1","-b:a","128k",stem+"-base.wav")
        wave=bytearray((root/(stem+"-base.wav")).read_bytes())
        start=wave.index(b"data")+8
        stride=kbps*125*n//rate
        wave[28:32]=(kbps*125).to_bytes(4,"little")
        wave[32:34]=stride.to_bytes(2,"little")
        for short in (False,True):
            frames=bytearray()
            for i in range(12):
                count=short_flags if short else control_flags
                header="1"+f"{40+i:07b}"+str(i%2)*count
                if i%2:
                    header+=f"{54+i:07b}"+"0011"*(count-1)
                envelope="01010"+"0"*short+"1010"+"0"*(bands-2-short)
                packet=header+("1" if short else "")+envelope
                if short:
                    packet=("0101" if i==0 else "")+"01001"+packet+"0"*(25-bands)
                else:
                    frames+=bytes(stride)
                packet+="000"*12+("111101" if short and kbps==16 else "011110")
                frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            wave[24:28]=(rate<<short).to_bytes(4,"little")
            wave[40]=(13 if kbps==16 else 5) if short else 1
            wave[start:]=frames
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            (root/(stem+(".wav" if short else "-fixed.wav"))).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",ff("-i",stem+"-fixed.wav","-f","f32le","-"))
        # Two discarded packets and the half-window centering offset.
        expected=ref[3*n//2:]+array.array("f",[0])*(n//2)
        actual=array.array("f",example("pcm",stem+".wav"))
        assert actual.tobytes()==example("pcm",stem+".wma")
        assert len(actual)==2*len(expected) and max(expected)>0.005
        assert max(abs(x-y) for x,y in zip(actual[::2],expected))<1e-7,stem
        example("seek",stem+".wav",stem+".wma")
    print("WMA1 short-window VLC and noise against fixed-window PCM OK")
    # Preserve real encoder VLC payloads under variable window headers.
    # Compare against decoding the original fixed-window streams, since
    # the reference decoder disagrees on variable WMA1 band layouts.
    for rate in (8000,11025,12000,16000,22050,24000,32000,44100,48000):
        stem=f"legacy-vlc-{rate}"
        source=stem+"-fixed.wav"
        ff("-f","lavfi","-i",f"anoisesrc=seed=31:r={rate}:d=0.6:a=0.2",
           "-c:a","wmav1","-b:a","128k",source)
        wave=bytearray((root/source).read_bytes())
        start=wave.index(b"data")+8
        length=int.from_bytes(wave[start-4:start],"little")
        stride=int.from_bytes(wave[32:34],"little")
        assert wave[40]==1 and length%stride==0
        wave[40]=5
        wave[32:34]=(stride+1).to_bytes(2,"little")
        frames=bytearray()
        # Two bits each for previous, current and next in the first
        # packet. Only the next size is needed in following packets.
        for i in range(start,start+length,stride):
            body=int.from_bytes(wave[i:i+stride],"big")
            frames+=(body<<(2 if i==start else 6)).to_bytes(stride+1,"big")
        wave[start:]=frames+bytes(len(frames)%2)
        wave[start-4:start]=len(frames).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (root/(stem+".wav")).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=array.array("f",ff("-i",source,"-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wma"))
        assert len(actual)==2*len(expected) and max(expected)>0.01
        assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002,stem
        assert actual.tobytes()==example("pcm",stem+".wav")==example("pcm",source)
        example("seek",stem+".wav",stem+".wma")
    print("WMA1 encoder VLC payloads in full-size variable windows OK")
    # Repack the fixed run/level payload without changing its coefficients.
    # Only escape positions need extra leading zeroes in a larger frame.
    entries=Path("src/vlc.txt").read_text().splitlines()[89].split()
    codes={bin(int(key,16))[3:]:int(value,16)
           for key,value in (entry.split(":") for entry in entries)}
    def widen_runs(payload,n,shift,gain):
        mag_bits=13-sum(gain>=threshold for threshold in (15,32,40,45))
        run_bits=n.bit_length()-1
        pos=0
        k=3
        result=""
        while k<n-n*9//100:
            start=pos
            while payload[start:pos] not in codes:
                pos+=1
                if pos>len(payload): raise ValueError("truncated WMA1 coefficient code")
            symbol=codes[payload[start:pos]]
            result+=payload[start:pos]
            if symbol==0:
                break
            if symbol==1:
                result+=payload[pos:pos+mag_bits]+"0"*shift
                pos+=mag_bits
                run=payload[pos:pos+run_bits]
                k+=int(run,2)
                result+=run
                pos+=run_bits
            else:
                k+=(symbol-1)>>8
            result+=payload[pos]
            pos+=1
            k+=1
        return result
    # Compare short windows with independently decoded fixed transforms
    # of the same length. Each source packet follows silent transforms.
    for rate,n,shift,bands,target,kbps,stereo in [(22050,1024,1,23,44100,128,False),
            (8000,512,2,18,44100,128,False),(8000,512,1,18,22050,28,False),
            (8000,512,1,18,22050,28,True)]:
        # Below 32 kb/s flag 5 uses a one-bit window index. At 22.05 kHz
        # the full transform spans 1024 samples and has 23 exponent bands.
        full=1024 if target==22050 else 2048
        target_bands=23 if target==22050 else 25
        stem=f"encoded-short-{n}-{kbps}-{1+stereo}"
        source=stem+"-source.wav"
        ff("-f","lavfi","-i",f"anoisesrc=seed=97:r={rate}:d=1.2:a=0.2",
           "-c:a","wmav1","-b:a",f"{kbps}k",source)
        wave=bytearray((root/source).read_bytes())
        start=wave.index(b"data")+8
        length=int.from_bytes(wave[start-4:start],"little")
        stride=int.from_bytes(wave[32:34],"little")
        assert length%stride==0
        fixed=bytearray()
        packets=[]
        size=format(shift,"01b" if kbps<32 else "02b")
        silent=(1<<shift)-1
        for i in range(start,start+length,stride):
            raw=wave[i:i+stride]
            fixed+=bytes(stride*silent)+raw
            body=format(int.from_bytes(raw,"big"),f"0{stride*8}b")
            # Verify the encoder's flat VLC envelope before extending
            # it to the destination grid.
            end=13+bands-1
            assert body[0]=="1" and body[1:8]!="1111111" and body[13:end]=="0"*(bands-1)
            packet=(size*2 if i==start else "")+(size+("000" if stereo else "0"))*silent+size
            packet+=("001" if stereo else "1")+body[1:8]+"1"+body[8:end]+"0"*(target_bands-bands)
            if stereo:
                # Silent left channel still ends at the next byte boundary.
                packet+="0"*(-len(packet)%8)
            packet+=widen_runs(body[end:],n,shift,1+int(body[1:8],2))
            packets.append(packet)
        dest_stride=(max(map(len,packets))+7)//8
        variable=b"".join(int(p.ljust(8*dest_stride,"0"),2).to_bytes(dest_stride,"big")
                          for p in packets)
        for name,frames,hz,width,flags in [(stem+"-control.wav",fixed,rate,stride,1),
                                           (stem+".wav",variable,target,dest_stride,5)]:
            if stereo and flags==5:
                wave[22:24]=(2).to_bytes(2,"little")
                wave[28:32]=(kbps*250).to_bytes(4,"little")
            wave[24:28]=hz.to_bytes(4,"little")
            wave[32:34]=width.to_bytes(2,"little")
            wave[40]=flags
            wave[start:]=frames+bytes(len(frames)%2)
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            (root/name).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        reference=array.array("f",ff("-i",stem+"-control.wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wma"))
        assert actual.tobytes()==example("pcm",stem+".wav")
        # Account for two discarded frames and the centered short window.
        pad=(full-n)//2
        expected=reference[2*(full-n)-pad:]+array.array("f",[0])*pad
        assert len(expected)*2==len(actual) and max(expected)>0.01
        assert max(abs(x-y) for x,y in zip(actual[int(stereo)::2],expected))<0.00002
        if stereo:
            assert not any(actual[::2])
        example("seek",stem+".wav",stem+".wma")
    print("WMA1 short-window encoder payload comparisons OK")
    from struct import pack
    # Vector groups include four magnitudes, two independent pairs or
    # single values with extensions. Signs follow all four magnitudes.
    for rate in (44100,48000):
        stride=256
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,stride,16,18,16,4,0,0,64)
        payload=bytearray()
        for i in range(42):
            groups=[]
            for j in range(9):
                signs=f"{(i+j)%16:04b}"
                groups.append("100000"+signs)
                groups.append("0"+"1110"+"00010"+signs)
                groups.append("0"+"001"+"1001"+"000011"+"011011"+signs[:3])
            if i%2:
                # A run can reach nine zeros partway through a group.
                groups+=["1000001010","11001","11001","1001110"]
                mode="0"
            else:
                groups+=["11001"]*4
                width=(i//2%3+1)*8
                extension="1"*(width//8-1)+"0"+f"{i+1:0{width}b}"
                groups+=["0"+"1110"+"001"+"1001"+"10110"+extension+"0110"]
                mode="1"+f"{len(groups):010b}"
            book=i//2%2
            body="0001"+mode+"11101001"+("1010011"*6+"11")+str(book)
            body+="".join(groups)+"000"+("0101011","1111111")[book]+"00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            payload+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
        stem=f"pro-vectors-{rate}"
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        actual=array.array("f",example("pcm",stem+".wav"))
        reference=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        assert len(actual)==2*len(reference)==41*4096 and max(reference)>0.01
        assert max(abs(a-b) for a,b in zip(actual[::2],reference))<0.00002
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    print("WMA Professional vector groups and adaptive run/level transitions OK")
    # Position the ninth zero (at 2048 samples) in each possible lane.
    # The adaptive threshold changes with the transform length.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),(32000,2048,25),
                         (96000,4096,28),(192000,8192,28)]:
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,128,16,18,16,4,0,0,64)
        payload=bytearray()
        for i in range(12):
            lane=i%4
            pulse=["100110","101111","110001","100111"][lane]+str(i%2)
            threshold=n//256+1
            zeros=0 if lane>=threshold else max(0,(threshold-(3-lane)+3)//4)
            body="00010"+"00000000"+"1"*bands+"0"+pulse+"11001"*zeros+"000010101100"
            packet=f"{i:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
            payload+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
        stem=f"pro-adaptive-{rate}.wav"
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (root/stem).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        actual=array.array("f",example("pcm",stem))
        ref=array.array("f",ff("-i",stem,"-f","f32le","-"))
        assert len(actual)==2*len(ref)==22*n
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000001
        example("seek",stem)
    # One long mono WMA Professional frame per packet. Exercise the
    # two run/level tables, varying scale steps, silence and overlap.
    for rate,stride in ((44100,128),(48000,256)):
        stem=f"pro-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,stride,16,18,16,4,0,0,64)
        width=(8*stride).bit_length()
        data=bytearray()
        for i in range(39):
            if i%7==0:
                body="000000"
            else:
                book=i%2
                scales="".join(("1","01","001","00000","00010")[(j+i)%5] for j in range(26))
                body="00011"+"0"*10+f"{(i-18)%64:06b}{i%4:02b}"+scales+str(book)
                codes=[("00","011","110","1110","101001"),("00","010","011","1000","1010")][book]
                body+="".join(codes[(j+i)%5]+str((j+i)%2) for j in range(35))
                body+=("0101011","1111111")[book]+"00"
            packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        reference=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==2*len(reference)==38*4096 and max(reference)>0.001
        assert max(abs(a-b) for a,b in zip(actual[::2],reference))<0.00002,stem
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    print("WMA Professional long mono frames, PCM and seeks OK")
    # Windows encoders mark sync packets, add a DRC byte and can set
    # the padding bit. The final frame occupies one to four packets.
    # In the split cases both length fields saturate at the packet size.
    for stride in (44,60,128,256):
        width=(8*stride).bit_length()
        capacity=8*stride-6-width
        data=bytearray()
        for i in range(21):
            body="0"*8+"00011"+"0"*10+f"{i%12:06b}00"+"1"*26+"0"
            body+=("00"+str(i%2))*(320 if i==20 else 80)+"010101110"
            length=len(body)+width
            prefix=min(length,8*stride)
            bits=f"{prefix:0{width}b}"+body
            packet=f"{i%16:04b}10"+"0"*width+bits[:capacity]
            data+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            bits=bits[capacity:]
            while bits:
                count=capacity if len(bits)>capacity else 8*stride
                part=f"{len(data)//stride%16:04b}10{count:0{width}b}"+bits[:capacity]
                data+=int(part.ljust(8*stride,"1"),2).to_bytes(stride,"big")
                bits=bits[capacity:]
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,0xc0)
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"drc-{stride}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    raw=example("pcm","drc-256.wav")
    assert len(raw)==20*2048*8
    for stride in (44,60,128):
        stem=f"drc-{stride}"
        ff("-i",stem+".wav","-c","copy",stem+".wma")
        assert raw==example("pcm",stem+".wav")==example("pcm",stem+".wma")
        if stride<128:
            check_modes(stem+".wma","pro-long-span")
        example("seek",stem+".wav",stem+".wma")
    # Keep a valid RIFF container while shortening the last frame or
    # making a whole additional packet appear to be final padding.
    wave=(root/"drc-44.wav").read_bytes()
    cut=wave.index(b"data")+8
    packets=wave[cut:]
    # Replace the final carry marker by a full continuation while
    # preserving its audio, then append a new empty final packet.
    last=int.from_bytes(packets[-44:],"big") & ((1<<337)-1)
    full=((int("011110",2)<<346) | (337<<337) | last).to_bytes(44,"big")
    extra=((int("100010",2)<<346) | (352<<337)).to_bytes(44,"big")
    for name,bad in [("missing",packets[:-44]),
                     ("excess",packets[:-44]+full+extra)]:
        path=root/f"drc-{name}.wav"
        path.write_bytes(wave[:4]+pack("<I",cut+len(bad)-8)+wave[8:cut-4]+pack("<I",len(bad))+bad)
        exe=Path("target/release/examples")/("pcm.exe" if os.name=="nt" else "pcm")
        run=sp.run([exe,path],capture_output=True,timeout=10)
        assert run.returncode and not run.stdout and b"Unsupported or invalid file" in run.stderr,name
    print("WMA Professional sync flags, DRC and saturated frame lengths OK")
    # A two-bit prefix fragment followed by two full continuation
    # packets and a partial one. Repacketize the same frames at a
    # larger stride for an independent PCM comparison.
    def spanning(stride):
        width=(stride*8).bit_length()
        capacity=stride*8-6-width
        data=bytearray()
        tail=""
        i=0
        while i<60 or tail:
            carry=min(len(tail),capacity)
            while i<60 and len(tail)<capacity:
                bins=(57,147,96,135)[i%4]
                body="00011"+"0"*10+f"{i%12:06b}00"+"1"*26+"0"
                body+=("00"+str(i%2))*bins+"01010110"
                length=width+len(body)+1
                assert length<1<<width
                more=i<59 and len(tail)+length<capacity
                tail+=f"{length:0{width}b}"+body+str(int(more))
                i+=1
            packet=f"{len(data)//stride%16:04b}00{carry:0{width}b}"+tail[:capacity]
            tail=tail[capacity:]
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,64)
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"span-{stride}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    spanning(128)
    spanning(32)
    ref=array.array("f",ff("-i","span-128.wav","-f","f32le","-"))
    actual=array.array("f",example("pcm","span-32.wav"))
    assert len(actual)==2*len(ref)==59*4096 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002
    ff("-i","span-32.wav","-c","copy","-packet_size","512","span-32.wma")
    assert actual.tobytes()==example("pcm","span-32.wma")==example("pcm","span-128.wav")
    example("seek","span-32.wav","span-32.wma")
    check_modes("span-32.wma", "pro-long-span")
    check_modes("span-128.wav")
    print("WMA Professional frames across three and four packets OK")
    # End each frame on a fresh packet boundary with zero fill. At a
    # 32-byte stride, these leave 216, 9, 6, 3 and 0 spare bits.
    def padded_frames(stem,channels,stride,bodies,tag=0x162,rate=44100):
        width=(stride*8).bit_length()
        capacity=stride*8-6-width
        data=bytearray()
        for body in bodies:
            length=width+len(body)
            assert length<1<<width
            frame=f"{length:0{width}b}"+body
            for pos in range(0,length,capacity):
                payload=frame[pos:pos+capacity]
                carry=len(payload) if pos else 0
                packet=f"{len(data)//stride%16:04b}00{carry:0{width}b}"+payload
                data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        fmt=pack("<HHIIHHHHIIII",tag,channels,rate,16000*channels,stride,16,18,16,
                 4 if channels==1 else 3,0,0,64)
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        raw=example("pcm",stem+".wav")
        assert raw==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        return raw
    bodies=[]
    for i in range(150):
        bins=(66,135,136,137,138)[i%5]
        body="00011"+"0"*10+f"{i%12:06b}00"+"1"*26+"0"
        bodies.append(body+("00"+str(i%2))*bins+"010101100")
    padded=padded_frames("padded",1,32,bodies)
    assert padded==padded_frames("aligned",1,128,bodies)
    ref=array.array("f",ff("-i","padded.wav","-f","f32le","-"))
    assert len(ref)==149*2048 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(array.array("f",padded)[::2],ref))<0.000002
    print("WMA Professional padded continuations and exact packet endings OK")
    # Repack the same coded frames without changing any samples. Full
    # packets split a frame, including splits inside its length prefix.
    for stride in (128,130,174):
        width=(stride*8).bit_length()
        capacity=stride*8-6-width
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,stride,16,18,16,4,0,0,64)
        def coded(i,more):
            body="00011"+"0"*10+f"{(i%27):06b}00"+"1"*26+"0"
            body+=("001" if i%2 else "000")*20+"01010110"+str(int(more))
            return f"{len(body)+width:0{width}b}"+body
        def packet(i,carry,body):
            bits=f"{i%16:04b}00{carry:0{width}b}"+body
            return int(bits.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        def write(name,payload):
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
            (root/name).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        count=148
        write("plain.wav",b"".join(packet(i,0,coded(i,False)) for i in range(count)))
        expected=example("pcm","plain.wav")
        output=bytearray()
        i=0
        tail=""
        while i<count or tail:
            body=tail
            carry=len(tail)
            tail=""
            while i<count and len(body)<capacity:
                size=len(coded(i,False))
                body+=coded(i,i+1<count and len(body)+size<capacity)
                i+=1
            tail=body[capacity:]
            output+=packet(len(output)//stride,carry,body[:capacity])
        name=f"pro-packed-{stride}"
        write(name+".wav",output)
        ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
        assert expected==example("pcm",name+".wav")==example("pcm",name+".wma")
        ref=array.array("f",ff("-i",name+".wav","-f","f32le","-"))
        actual=array.array("f",expected)
        assert len(actual)==2*len(ref)
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.00002
        example("seek",name+".wav",name+".wma")
    print("Packed and split WMA Professional frames OK")
    # Explicit gain extensions on both sides of the signed range.
    # Valid bits in the extended header may differ from the WAV field.
    for rate in (44100,48000):
        for nominal,depth in [(8,8),(16,16),(16,20),(24,24),(16,24),(32,32)]:
            stem=f"pro-gain-{rate}-{nominal}-{depth}"
            fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,128,nominal,18,depth,4,0,0,64)
            data=bytearray()
            levels=[-95,-65,-63,-62,-33,-32,-31,0,30,31,32,45,61,62,63,0]
            for i,q in enumerate(levels*3):
                base=min(31,max(-32,q))
                gain=f"{base%64:06b}"
                if base in (-32,31):
                    repeats,last=divmod(abs(q-base),31)
                    gain+="11111"*repeats+f"{last:05b}"
                # One signed coefficient, uniform scale across all bands.
                body="00011"+"0"*10+gain+"00"+"1"*26+"000"+str(i%2)+"010101100"
                packet=f"{i%16:04b}"+"0"*13+f"{len(body)+11:011b}"+body
                data+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
            (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
            ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
            ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",example("pcm",stem+".wav"))
            assert len(actual)==2*len(ref)==47*4096 and max(map(abs,ref))>0.1
            for j in range(0,len(ref),2048):
                block=ref[j:j+2048]
                error=max(abs(a-b) for a,b in zip(actual[2*j:2*j+4096:2],block))
                assert error<0.00001*max(map(abs,block)),(stem,j,error,max(map(abs,block)))
            assert actual.tobytes()==example("pcm",stem+".wma")
            example("seek",stem+".wav",stem+".wma")
    print("WMA Professional sample precision and extended gains OK")
    # Cover the entire frequency grid with stepped scales and signed
    # unit coefficients. The frame length controls both overlap and seek.
    # Band counts for default, double, half and quarter frame options.
    configurations=[
        (8000,512,18,18,17),(11025,512,20,20,17),(12000,512,20,20,17),
        (16000,512,22,21,17),(22050,1024,23,23,20),(24000,2048,23,23,23),
        (32000,2048,25,25,24),(44100,2048,26,26,23),(48000,2048,26,26,23),
        (64000,4096,27,27,26),(88200,4096,28,28,25),(96000,4096,28,28,25),
        (176400,8192,28,28,25),(192000,8192,28,28,25)]
    cases=[]
    for rate,base,normal,half,quarter in configurations:
        cases.extend([(rate,base,normal,64),(rate,base//2,half,68),(rate,base//4,quarter,70)])
        if base<8192:
            cases.append((rate,base*2,normal,66))
    # For each of 20675, 28575 and 41375 Hz these rates put a rounding
    # threshold less than a hertz below and above the band boundary.
    cases.extend((rate,4096,28,64) for rate in (89046,88492,92231,93412,90384,95694))
    # Nonstandard rates and both sides of the frame-length cutoffs.
    cases.extend([
        (9000,512,19,64),(15999,512,22,64),(16001,1024,22,64),(18900,1024,22,64),
        (22049,1024,23,64),(22051,2048,23,64),(23000,2048,23,64),(37800,2048,25,64),
        (47999,2048,26,64),(48001,4096,26,64),(50000,4096,26,64),(64001,4096,27,64),
        (80000,4096,27,64),(96001,8192,28,64),(128000,8192,28,64),(176399,8192,28,64)])
    for rate,n,bands,flags in cases:
        stem=f"pro-spectrum-{rate}-{flags}"
        stride=n//2
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,rate//2,stride,16,18,16,4,0,0,flags)
        width=(8*stride).bit_length()
        data=bytearray()
        for i in range(19):
            scales="".join(("01","001")[(i+j)%2] for j in range(bands))
            body="00011"+"0"*(n.bit_length()-2)+"00000011"+scales+"0"
            body+=("000001" if i%2 else "001000")*(n//2-1)+"000010101100"
            packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==36*n and max(map(abs,ref))>0.1,stem
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        assert actual.tobytes()==example("pcm",stem+".wma")
        ext=b"\xfe\xff"+fmt[2:16]+pack("<HHII",40,16,4,0x162)
        ext+=bytes.fromhex("00001000800000aa00389b71")+fmt[18:]
        wave=b"WAVEfmt "+pack("<I",len(ext))+ext+b"data"+pack("<I",len(data))+data
        (root/(stem+"-ext.wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        assert actual.tobytes()==example("pcm",stem+"-ext.wav")
        example("seek",stem+".wav",stem+".wma",stem+"-ext.wav")
    print(f"WMA Professional full spectrum and seeks at {len(cases)} frame size/rate combinations OK")
    # Channel-group masks address only unassigned speakers. Compare the
    # stereo fold against a separate mix of the reference decoder's PCM.
    for channels,speakers in [(3,7),(4,51),(5,55),(6,63),(7,1807),(8,1599)]:
        stem=f"pro-group-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,64000,512,16,18,16,speakers,0,0,64)
        payload=bytearray()
        for i in range(21):
            bands="".join(str((j+i)%2) for j in range(26))
            size=min(channels,6)
            tail=["","","10"][channels-size]
            group="1"*size+"0"*(channels-size)
            angles="".join(f"{(j*11+i)%64:06b}" for j in range(channels*(channels-1)//2))
            signs="".join(str((i+j)%2) for j in range(channels))
            pair="11"+"0"*(channels-2)+("01" if i%2 else "00"+bands)
            pair+=["","","01"][channels-2] if channels<=4 else "1"*(channels-2)+"0"
            transform=["1"*channels+"0",group+"101"+tail,group+"100"+bands+tail,
                       pair,pair,"1"*channels+"11"+angles+signs+"1",
                       "1"*channels+"11"+angles+signs+"0"+bands][i%7]
            used="".join(str(int((i+j)%3!=0)) for j in range(channels))
            body="00000"+transform+used+"1"+"0"*(10*channels)
            body+=f"{i:06b}"+"001"+"".join("11" if j%2 else "0" for j in range(channels))
            for j in range(channels):
                body+="00"+"".join(("01","001")[(k+j)%2] for k in range(26))
            for j,active in enumerate(used):
                if active=="1":
                    body+="0"+("00"+str((i+j)%2))*(13+j*3)+"0101011"
            body+="00"
            packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
            payload+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(ref)==20*2048*channels and len(actual)==20*4096
        order=[j for j in range(11) if speakers&(1<<j)]
        for side in (0,1):
            sources=[order.index(j) for j in (2,4+side,8,9+side) if j in order]
            for frame in range(20):
                def mixed(t):
                    k=t*channels
                    return ref[k+side]+sum(ref[k+j] for j in sources)/math.sqrt(2)
                error=max(abs(actual[2*t+side]-mixed(t)) for t in range(frame*2048,(frame+1)*2048))
                assert error<0.000002,(stem,side,frame,error)
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    print("WMA Professional multichannel matrices and stereo downmix OK")
    # Shared subframe layouts. Alternate short and full frames across
    # buffer refills, including scale reuse and delayed first activity.
    for channels in (1,2):
        for depth in (1,2,3,4):
            stem=f"pro-short-{channels}-{depth}"
            fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,1024,16,18,16,
                     4 if channels==1 else 3,0,0,64+8*depth)
            payload=bytearray()
            for i in range(37):
                shift=0 if i%5==4 else depth
                n=2048>>shift
                bands=[26,26,23,19,14][shift]
                body="1"+("1"*([0,1,6,14,45][depth]) if shift else ("00" if depth==3 else "0"))
                first=i%2 if shift else 0
                for j in range(1<<shift):
                    body+=("000" if channels==1 else "00000") if not j else ("00" if channels==1 else "000")
                    if channels==2:
                        body+="10" if i%2 else "01"
                    if j<first:
                        body+="0"*channels
                        continue
                    body+="1"*channels+"1"+"0"*((n.bit_length()-2)*channels)
                    body+=f"{(i+j)%12:06b}"+("00000" if channels==2 else "")
                    for ch in range(channels):
                        if j:
                            body+=str(int(j==first))
                        if j==first:
                            body+="00"+"".join(("001","01")[(k+ch)%2] for k in range(bands))
                    for ch in range(channels):
                        body+="0"+("00"+str((i+j+ch)%2))*(11+ch)+"0101011"
                body+="00"
                packet=f"{i%16:04b}00"+"0"*14+f"{len(body)+14:014b}"+body
                payload+=int(packet.ljust(8192,"0"),2).to_bytes(1024,"big")
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
            (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
            ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
            ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
            actual=array.array("f",example("pcm",stem+".wav"))
            assert len(actual)==36*4096 and len(ref)==36*2048*channels
            error=max(abs(a-ref[k//2*channels+k%channels]) for k,a in enumerate(actual))
            assert error<0.000002,(stem,error)
            assert actual.tobytes()==example("pcm",stem+".wma")
            example("seek",stem+".wav",stem+".wma")
    print("WMA Professional shared subframes and transitions OK")
    # Mix unequal subframes in one frame. Each of the three possible
    # half-window positions meets both long and short neighbors.
    for channels in (1,2,6):
        stem=f"pro-mixed-windows-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,512,16,18,16,
                 {1:4,2:3,6:63}[channels],0,0,80)
        payload=bytearray()
        for i in range(38):
            layout=[(1,2,2),(2,1,2),(2,2,1),(0,)][i%4]
            body="1"+"".join(["0","10","11"][k] for k in
                             (layout[:-1] if layout[-1]==2 else layout))
            for j,shift in enumerate(layout):
                body+=("000" if channels==1 else "00000") if not j else ("00" if channels==1 else "000")
                body+={1:"",2:"10",6:"1111110"}[channels]
                if j!=(i//4)%len(layout):
                    body+="0"*channels
                    continue
                body+="1"+"0"*(channels-1)+"1"+"0"*((10-shift)*channels)
                body+="000011"+("" if channels==1 else "000"+"0"*channels)
                body+=(("1" if j else "")+"00"+"1"*[26,26,23][shift])*channels
                body+="0"+("00"+str(i%2))*23+"0101011"
            body+="00"
            packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
            payload+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==37*4096 and len(ref)==37*2048*channels
        assert max(abs(a-b) for a,b in zip(actual[::2],ref[::channels]))<0.000002
        example("seek",stem+".wav")
    print("WMA Professional mixed subframe sizes OK")
    # Reuse a stepped envelope across both directions of a size change.
    # Encode enough consecutive coefficients to expose boundary rounding.
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,32000,1024,16,18,16,4,0,0,80)
    payload=bytearray()
    for i in range(35):
        layout=[(1,2,2),(2,1,2),(2,2,1)][i%3]
        body=["11011","11110","1111110"][i%3]
        for j,shift in enumerate(layout):
            body+=("00" if j else "000")+"11"+"0"*(10-shift)+"000000"
            if j:
                # Update two bands, then reuse the new grid in the next block.
                body+="111011101" if i>=18 and j==1 else "0"
            else:
                body+="00"+("001" if i%2 else "01")*(26 if shift==1 else 23)
            body+="0"+("00"+str((j+i)%2))*((2048>>shift)-1)+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*14+f"{len(body)+14:014b}"+body
        payload+=int(packet.ljust(8192,"0"),2).to_bytes(1024,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
    (root/"pro-remap.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",ff("-i","pro-remap.wav","-f","f32le","-"))
    actual=array.array("f",example("pcm","pro-remap.wav"))
    assert len(actual)==2*len(ref)==34*4096
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002
    example("seek","pro-remap.wav")
    print("WMA Professional cross-size scale reuse OK")
    # Escape run widths follow the current transform, even with the
    # same frame length and when the first transform is silent.
    for shift in (1,2,3,4):
        n=2048>>shift
        stem=f"pro-short-escape-{n}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,256,16,18,16,4,0,0,64+shift*8)
        payload=bytearray()
        for i in range(24):
            body="1"*[0,2,7,15,46][shift]
            for j in range(1<<shift):
                body+="00" if j else "000"
                if j!=i%(1<<shift):
                    body+="0"
                    continue
                book=i%2
                body+="11"+"0"*(n.bit_length()-2)+"100001"
                body+=("1" if j else "")+"00"+"1"*[0,26,23,19,14][shift]+str(book)
                esc=["01001010","111100010"][book]
                for k,run in enumerate(("0","1011","110"+format(n//2,f"0{n.bit_length()-1}b"))):
                    value=[132,320,686][k]+i
                    body+=esc+"1"*k+"0"+format(value,f"0{8*(k+1)}b")+run+str((i+k)%2)
                body+=["0101011","1111111"][book]
            body+="00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            payload+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(payload))+payload
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==23*4096 and max(map(abs,ref))>0.001
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        example("seek",stem+".wav")
    print("WMA Professional short subframe coefficient escapes OK")
    # Assign the long window to either channel in either mask order.
    # The other channel has two short windows and its own scale history.
    stem="pro-independent"
    fmt=pack("<HHIIHHHHIIII",0x162,2,44100,32000,256,16,18,16,3,0,0,72)
    data=bytearray()
    for i in range(39):
        body=("01010","00110","01001","00101")[i%4]+"00"
        lengths=(1024,2048,1024) if i%4 in (0,3) else (2048,1024,1024)
        for j,n in enumerate(lengths):
            body+="000"
            if (i+j)%7==0:
                body+="0"
                continue
            body+="11"+"0"*(n.bit_length()-2)+f"{(i+j)%12:06b}"
            body+=("0" if (i+lengths.index(1024))%7 else "100"+"1"*26) if j==2 else "00"+"1"*26
            body+="0"+("00"+str((i+j)%2))*(7+j*11)+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ff("-i",stem+".wav","-c","copy",stem+".wma")
    ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",example("pcm",stem+".wav"))
    assert len(actual)==len(ref)==38*4096 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(actual,ref))<0.000002,stem
    assert actual.tobytes()==example("pcm",stem+".wma")
    example("seek",stem+".wav",stem+".wma")
    print("WMA Professional independent channel windows OK")
    # The front pair stays coupled while center uses shorter windows.
    stem="pro-independent-center"
    fmt=pack("<HHIIHHHHIIII",0x162,3,44100,32000,256,16,18,16,7,0,0,72)
    data=bytearray()
    for i in range(36):
        body=("011001" if i%2 else "00011110")+"00"
        body+="00001101"+"0"*20+"00000000000"+("00"+"1"*26)*2
        body+="0"+"000"*12+"0101011"
        for j in range(2):
            body+="00011"+"0"*9+"000000"+("0" if j else "00"+"1"*26)
            body+="0"+("00"+str((i+j)%2))*17+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",example("pcm",stem+".wav"))
    assert len(actual)==35*4096 and len(ref)==35*6144
    assert max(abs(a-ref[k//2*3+k%2]-ref[k//2*3+2]/2**0.5) for k,a in enumerate(actual))<0.000002
    example("seek",stem+".wav")
    print("WMA Professional coupled pair with independent center OK")
    # Two quarter windows on the right rejoin a left half-window.
    # From the midpoint onward both channels use the same block.
    stem="pro-join"
    fmt=pack("<HHIIHHHHIIII",0x162,2,44100,32000,256,16,18,16,3,0,0,80)
    data=bytearray()
    for i in range(34):
        body=("0101011111110" if i%2 else "0101011111111")+"00"
        for j,n in enumerate((1024,512,512)):
            body+="00011"+"0"*(n.bit_length()-2)+"000000"
            body+="0" if j==2 else "00"+"1"*(26 if j==0 else 23)
            body+="0"+"000"*13+"0101011"
        for j in range(1 if i%2 else 2):
            body+="00001101"+"0"*(18 if i%2 else 16)+"0000000000000"
            body+="0"+"001"*31+"0101011"
        body+="00"
        packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
        data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",example("pcm",stem+".wav"))
    assert len(actual)==len(ref)==33*4096
    assert max(abs(a-b) for a,b in zip(actual,ref))<0.000002,stem
    example("seek",stem+".wav")
    print("WMA Professional independent channels rejoining mid-frame OK")
    # The external decoder rejects mode 11. Decode the same coefficient
    # planes independently and apply a constant orthogonal matrix in PCM.
    import math
    fmt=pack("<HHIIHHHHIIII",0x162,2,44100,32000,256,16,18,16,3,0,0,64)
    def rotation_stream(stem,mode):
        data=bytearray()
        for i in range(21):
            body="00000"+mode+"111"+"0"*20+f"{i%8:06b}"+"0"*5+("00"+"1"*26)*2
            for ch in range(2):
                body+="0"+("00"+str((i//(1+ch))%2))*(1+ch)+"0101011"
            body+="00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    rotation_stream("pro-basis","10")
    ref=array.array("f",ff("-i","pro-basis.wav","-f","f32le","-"))
    assert len(ref)==20*4096 and max(map(abs,ref))>0.001
    for angle,signs,mask in [(0,"11","1"),(16,"01","1"),(32,"00","1"),
                             (49,"10","01"+"0"*25),(63,"11","00"+"1"*25)]:
        stem=f"pro-rotation-{angle}"
        rotation_stream(stem,"11"+f"{angle:06b}"+signs+mask)
        theta=math.pi*(32-angle)/64
        x,y=math.cos(theta),math.sin(theta)
        a,b=[1 if v=="1" else -1 for v in signs]
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==len(ref)
        for k in range(0,len(ref),2):
            l,r=ref[k:k+2]
            if mask[:2]!="00":
                l,r=a*x*l-b*y*r,a*y*l+b*x*r
            assert max(abs(actual[k]-l),abs(actual[k+1]-r))<0.000002,stem
        example("seek",stem+".wav")
    check_modes("pro-rotation-16.wav", "pro-custom-stereo")
    check_modes("pro-basis.wav")
    print("WMA Professional signed stereo rotations and masks OK")
    # Embed each custom pair in a three-channel rotation. Two zero-angle
    # rotations leave the silent center channel untouched, so the reference
    # can synthesize the coupled spectrum without using its missing pair mode.
    pairs=[]
    for channels in (2,3):
        stem=f"pro-embed-{channels}"
        fmt=pack("<HHIIHHHHIIII",0x162,channels,44100,32000,512,16,18,16,
                 3 if channels==2 else 7,0,0,64)
        data=bytearray()
        for i in range(258):
            angle=(i//4)%64
            signs=f"{i%4:02b}"
            mask="0"+"".join(str((j+i//2)%2) for j in range(26)) if i%3 else "1"
            if channels==3:
                matrix="11111"+f"{angle:06b}"+"100000"*2+signs+"1"
            else:
                matrix="11"+f"{angle:06b}"+signs
            body="00000"+matrix+mask+("11" if channels==2 else "110")
            body+="1"+"0"*(10*channels)+f"{i%6:06b}"+"000"+"0"*channels
            body+=("00"+"1"*26)*channels
            for ch in range(2):
                body+="0"+("00"+str((i+ch)%2))*(281+ch*58)+"0101011"
            body+="00"
            if channels==2:
                pairs.append(body)
            packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
            data+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",ff("-i","pro-embed-3.wav","-f","f32le","-"))
    actual=array.array("f",example("pcm","pro-embed-2.wav"))
    assert len(ref)==257*2048*3 and len(actual)==257*4096
    assert max(map(abs,ref[2::3]))<1e-7
    for side in (0,1):
        assert max(abs(a-b) for a,b in zip(actual[side::2],ref[side::3]))<0.000002
    ff("-i","pro-embed-2.wav","-c","copy","pro-embed.wma")
    assert example("pcm","pro-embed.wma")==actual.tobytes()
    example("seek","pro-embed-2.wav","pro-embed.wma")
    # At 128 bytes, the full-band and masked rotations take two and
    # three packets respectively. Reuse the independently checked PCM.
    assert padded_frames("padded-pairs",2,128,pairs)==actual.tobytes()
    check_modes("padded-pairs.wma","pro-custom-stereo","pro-long-span")
    print("WMA Professional all stereo rotations against three-channel PCM OK")
    # Trims affect presentation after overlap. The priming frame has
    # no output, so its otherwise valid counts cannot shorten playback.
    for ch in (1,2):
        stem=f"pro-trim-{ch}"
        fmt=pack("<HHIIHHHHIIII",0x162,ch,44100,32000,256,16,18,16,4 if ch==1 else 3,0,0,64)
        data=bytearray()
        count=0
        for i in range(42):
            start=(33,0,500,37,0,2048,0)[i%7]
            tail=(47,3,1547,0,0,0,411)[i%7]
            if i:
                count+=2048-start-tail
            body="0" if ch==2 else ""
            body+="1"+(f"1{start:012b}" if start else "0")+(f"1{tail:012b}" if tail else "0")
            body+="0011" if ch==1 else "00001101"
            body+="0"*(10*ch)+f"{i%19:06b}"+"0"*(5 if ch==2 else 0)
            body+=("00"+"1"*26)*ch+"0"+("00"+str(i%2))*(i+9)+"010101100"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==count*2 and len(ref)==count*ch,(stem,len(ref),count)
        assert max(abs(a-b) for a,b in zip(actual[::3-ch],ref))<0.000002,stem
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    print("WMA Professional leading and trailing trims and seeks OK")
    # Long stereo blocks with independent levels. Alternate the transform
    # and coded channels so a seek must restore both overlap tails.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),(32000,2048,25),(44100,2048,26),
                         (48000,2048,26),(96000,4096,28),(192000,8192,28)]:
        stem=f"pro-stereo-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,2,rate,32000,256,16,18,16,3,0,0,64)
        data=bytearray()
        extended=bytearray()
        for i in range(37):
            mask="".join(str((i+j)%2) for j in range(bands))
            transform=("10","01","00"+mask)[i%3]
            used=("10","01","11","11","00")[i%5]
            body="00000"+transform+used
            if used!="00":
                counts=[i%5,(i+2)%5]
                body+="1"+"".join(format(v,f"0{n.bit_length()-2}b") for v in counts)
                body+=f"{(i-14)%64:06b}"+("00000","010110101","001011")[i%3]
                for ch in range(2):
                    body+=f"{(i+ch)%4:02b}"
                    body+="".join(("01","001")[(j+ch)%2] for j in range(bands))
                for ch in range(2):
                    if used[ch]=="1":
                        book=(i+ch)%2
                        body+=str(book)+("100000"+f"{i%16:04b}")*counts[ch]
                        body+=("000" if ch==0 else "001")*67+("0101011","1111111")[book]
            body+="00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
            if rate==32000:
                # Add opaque side data before the same coded spectrum.
                # Direct and escaped lengths include a zero-width escape.
                size=(1,2,3,1,87,394,512)[i%7]
                width=(size-1).bit_length()
                code=f"{size:02b}" if i%7<3 else "00"+f"{width:04b}"+(f"{size-1:0{width}b}" if width else "")
                extra=body[:2]+"1"+code+"1"*size+body[3:]
                bits=packet[:18]+f"{len(extra)+12:012b}"+extra
                extended+=int(bits.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==len(ref)==72*n and max(map(abs,ref))>0.001,stem
        error=max(abs(a-b) for a,b in zip(actual,ref))
        assert error<0.000002,(stem,error)
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        if rate==32000:
            fmt=fmt[:-2]+pack("<H",0x20c6)
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(extended))+extended
            (root/"pro-base.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
            ff("-i","pro-base.wav","-c","copy","-packet_size","512","pro-base.wma")
            for ext in (".wav",".wma"):
                assert example("pcm","pro-base"+ext)==actual.tobytes()
            check_modes("pro-base.wav","pro-base-only")
            example("seek","pro-base.wav","pro-base.wma")
    print("WMA Professional stereo, channel gains, band masks and seeks OK")
    # Every ordinary run/level code with both signs. Read only the code
    # bits from the project table. The oracle supplies positions and levels.
    tables=(Path(__file__).resolve().parents[1]/"src/wmapro_vlc.txt").read_text().splitlines()
    for book in range(2):
        stem=f"pro-book-{book}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,128,16,18,16,4,0,0,64)
        words=[bin(int(pair.split(":")[0],16))[3:] for pair in tables[book].split()]
        end,esc=[("0101011","01001010"),("1111111","111100010")][book]
        data=bytearray()
        codes=[word for word in words if word not in (end,esc)]
        assert len(codes)==(270,242)[book]
        for i,code in enumerate(codes*2):
            body="00011"+"0"*18+"1"*26+str(book)+code+str(int(i>=len(codes)))+end+"00"
            packet=f"{i%16:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
            data+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==(2*len(codes)-1)*4096
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
    print("All 512 WMA Professional run/level pairs with both signs OK")
    # The second band changes level while the first stays fixed. Place
    # eight unit coefficients on each side of the 44.1 kHz boundary.
    scale_codes=[bin(int(pair.split(":")[0],16))[3:] for pair in tables[2].split()]
    assert len(scale_codes)==121
    stem="pro-all-scales"
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,128,16,18,16,4,0,0,64)
    data=bytearray()
    for i,code in enumerate(scale_codes):
        body="00011"+"0"*18+"1"+code+"1"*24+"0"+"000"*16+"010101100"
        packet=f"{i%16:04b}00"+"0"*11+f"{len(body)+11:011b}"+body
        data+=int(packet.ljust(1024,"0"),2).to_bytes(128,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
    ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",example("pcm",stem+".wav"))
    assert len(actual)==2*len(ref)==120*4096
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.00000002
    assert actual.tobytes()==example("pcm",stem+".wma")
    example("seek",stem+".wav",stem+".wma")
    print("All 121 WMA Professional scale differences and seeks OK")
    # A flat first envelope followed by sparse changes over a unit spectrum.
    # Sweep every prefix with both signs, then exercise the explicit run,
    # the final band (no terminator) and multiple changes in one block.
    stem="pro-scale-updates"
    fmt=pack("<HHIIHHHHIIII",0x162,1,44100,16000,512,16,18,16,4,0,0,72)
    words=[bin(int(pair.split(":")[0],16))[3:] for pair in tables[6].split()]
    esc="100001100"
    updates=[word+sign+"01" for sign in "01" for word in words if word not in (esc,"01")]
    assert len(updates)==236
    updates+=["01","11011101",esc+"0000011100110101",esc+"00000011110010","01"]
    data=bytearray()
    for i,update in enumerate(updates):
        body="1100011"+"0"*15+f"{i%4:02b}"+"1"*26+"00101011"
        body+="0011"+"0"*15+"1"+update+"0"+"000"*1000+"010101100"
        packet=f"{i%16:04b}00"+"0"*13+f"{len(body)+13:013b}"+body
        data+=int(packet.ljust(4096,"0"),2).to_bytes(512,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
    actual=array.array("f",example("pcm",stem+".wav"))
    assert len(actual)==2*len(ref)==(len(updates)-1)*4096 and max(map(abs,ref))>0.001
    assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
    example("seek",stem+".wav")
    print("WMA Professional sparse scale updates and seeks OK")
    # Long VLC prefixes and escaped magnitudes of all three widths.
    # Use a high bin after the short runs to check the size-dependent run.
    for rate,n,bands in [(8000,512,18),(22050,1024,23),(44100,2048,26),
                         (96000,4096,28),(192000,8192,28)]:
        stem=f"pro-escape-{rate}"
        fmt=pack("<HHIIHHHHIIII",0x162,1,rate,16000,256,16,18,16,4,0,0,64)
        data=bytearray()
        for i in range(34):
            book=i%2
            esc=("01001010","111100010")[book]
            body="00011"+"0"*(n.bit_length()-2)+"10000100"+"1"*bands+str(book)
            body+=("010000111010001001001","1111110011110000000100")[book]+str(i//2%2)
            for j,run in enumerate(["0","1000","1001","1010","1011","110"+format(n//2,f"0{n.bit_length()-1}b")]):
                width=8*(1+j%3)
                value=(137,327,672)[j%3]+i
                body+=esc+"1"*(width//8-1)+"0"+format(value,f"0{width}b")+run+str((j+i)%2)
            body+=("0101011","1111111")[book]+"00"
            packet=f"{i%16:04b}00"+"0"*12+f"{len(body)+12:012b}"+body
            data+=int(packet.ljust(2048,"0"),2).to_bytes(256,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==2*len(ref)==66*n and max(map(abs,ref))>0.001,stem
        assert max(abs(a-b) for a,b in zip(actual[::2],ref))<0.000002,stem
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    print("WMA Professional escaped runs, magnitudes and seeks OK")
    # The same packet index drives WMA Lossless. Each 16-bit mono
    # block exceeds one packet, leaving zero fill after its final bits.
    # Trim selected tails to check that padding never advances the clock.
    bodies=[]
    expected=array.array("f")
    for i in range(36):
        values=[(i*83+j*37)%65536-32768 for j in range(512)]
        trim=(i*73)%512
        expected.extend(x/32768 for x in values[:512-trim] for _ in range(2))
        body=f"0101{trim:010b}010"
        bodies.append(body+"".join(f"{x%65536:016b}" for x in values)+"00")
    assert padded_frames("lossless-fill",1,1024,bodies,0x163,8000)==expected.tobytes()
    print("WMA Lossless padded continuations with tail trims OK")
    # WMA Lossless literal blocks have no priming frame. Compare directly
    # to the known source values, including both signed extrema.
    for rate,n,ch,depth,flags in [
        (8000,512,1,16,64),(22050,1024,2,16,64),(44100,2048,1,24,64),
        (48000,2048,2,24,64),(96000,4096,2,16,64),(96000,8192,1,24,66),
        (22050,512,2,24,68),(8000,128,2,16,70),
        (9000,512,1,16,64),(16001,1024,1,16,64),(22051,2048,2,16,64),
        (37800,2048,1,24,64),(48001,4096,1,24,64),(96001,8192,1,16,64)]:
        stem=f"lossless-raw-{rate}-{flags}"
        stride=n*ch*depth//8+32
        width=(stride*8).bit_length()
        fmt=pack("<HHIIHHHHIIII",0x163,ch,rate,stride*rate//n,stride,depth,18,depth,
                 4 if ch==1 else 3,0,0,flags)
        data=bytearray()
        expected=array.array("f")
        for i in range(21):
            shift=i%6
            bits=depth-shift
            half=1<<(bits-1)
            channels=[]
            for c in range(ch):
                values=[-half,half-1,0,-1]+[((j*719+i*103+c*71)%(2*half))-half for j in range(n-4)]
                channels.append(values)
            trim=n//3 if i==20 else 0
            for l,r in zip(channels[0][:n-trim],channels[-1][:n-trim]):
                expected.extend((l/half,r/half))
            prefix="0101"+format(trim,f"0{n.bit_length()}b") if trim else "00"
            body=prefix+"01"+("0" if not shift else "1"+f"{shift:05b}")
            body+="".join(format(x%(2*half),f"0{bits}b") for values in channels for x in values)+"00"
            packet=f"{i%16:04b}00"+"0"*width+f"{len(body)+width:0{width}b}"+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        for ext in (".wav",".wma"):
            assert example("pcm",stem+ext)==expected.tobytes(),(stem,ext)
        example("seek",stem+".wav",stem+".wma")
    print("WMA Lossless literal blocks, omitted low bits and indexed seeks OK")
    # Windows 0x1a1 carries a DRC byte, then the trim flags and tiles
    # without any frame length. Pack the same signal at three strides
    # to exercise full continuations, multiple starts and a final trim.
    for stride in (1100, 5000, 10000):
        n=2048
        width=(8*stride).bit_length()
        capacity=8*stride-6-width
        fmt=pack("<HHIIHHHHIIII",0x163,1,44100,88200,stride,16,18,16,4,0,0,0x1a1)
        expected=array.array("f")
        stream=""
        starts=[]
        for i in range(21):
            trim=917 if i==20 else 0
            values=[(j*719+i*103)%65536-32768 for j in range(n)]
            for value in values[:n-trim]:
                expected.extend((value/32768,)*2)
            starts.append(len(stream))
            body="11111"+f"{i:08b}"+("101"+f"{trim:012b}" if trim else "0")+"010"
            body+="".join(f"{x%65536:016b}" for x in values)
            more=i<20 and (len(stream)+len(body)+1)//capacity==len(stream)//capacity
            stream+=body+str(int(more))
        data=bytearray()
        for i,pos in enumerate(range(0,len(stream),capacity)):
            carry=next((x-pos for x in starts if pos<=x<pos+capacity),capacity)
            packet=f"{i%16:04b}10"+f"{carry:0{width}b}"+stream[pos:pos+capacity]
            data+=int(packet.ljust(stride*8,"1"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        name=f"lossless-unprefixed-{stride}.wav"
        (root/name).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        assert example("pcm",name)==expected.tobytes(),stride
        example("seek",name)
    print("WMA Lossless unprefixed packet groups and trimmed seeks OK")
    # Split consecutive literal blocks. A packet can also
    # carry the following frame. Check the first and last PCM samples.
    for ch,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        stem=f"lossless-surround-{ch}"
        n=512
        stride=n*ch*2+128
        width=(stride*8).bit_length()
        fmt=pack("<HHIIHHHHIIII",0x163,ch,8000,stride*8000//n,stride,16,18,16,mask,0,0,64)
        data=bytearray()
        expected=array.array("f")
        order=[j for j in range(11) if mask>>j&1]
        frames=[]
        for i in range(20):
            values={k:(i+1)*(k+31)*(-1)**k for k in order}
            l=values[0]+sum(values.get(k,0) for k in (2,4,8,9))/math.sqrt(2)
            r=values[1]+sum(values.get(k,0) for k in (2,5,8,10))/math.sqrt(2)
            expected.extend([l/32768,r/32768]*n)
            body="00010"+"".join(f"{values[k]%65536:016b}"*n for k in order)+"00"
            frames.append(f"{len(body)+width:0{width}b}"+body)
        # Pack frames across packet boundaries and terminate on the last tail.
        payload=8*stride-6-width
        remaining=""
        seq=0
        while frames or remaining:
            content=remaining
            carry=len(remaining)
            while frames and len(content)<payload:
                item=frames.pop(0)
                if frames and len(content)+len(item)<payload:
                    item=item[:-1]+"1"
                content+=item
            remaining=content[payload:]
            packet=f"{seq%16:04b}00"+format(carry,f"0{width}b")+content[:payload]
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
            seq+=1
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==len(expected) and max(abs(a-b) for a,b in zip(actual,expected))<1e-7,stem
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    print("WMA Lossless packet continuations and multichannel speaker routing OK")
    # Single-stage adaptive prediction. Each frame resets the filter.
    # The input includes inactive channels, both signs, initial scale
    # changes and a large jump after zero to exercise the escape code.
    import random
    for rate,n,ch,depth,mask in [(8000,512,1,16,4),(22050,1024,2,24,3),
                                  (44100,2048,1,24,4),(8000,512,6,16,63)]:
        stem=f"lossless-pred-{rate}-{ch}"
        rng=random.Random(188)
        frames=[]
        for i in range(35):
            header="001"+"0"*5
            if ch==6 and i==5:
                # Two prior six-channel samples and the current
                # sample's earlier channels, in speaker order.
                header="0010001"+"00001111"+"1"+"0110"
                header+="".join(format((j*17)%39,"08b") for j in range(12*ch+ch*(ch-1)//2))
                header+="0"
            for c in range(ch):
                order=16+8*((i+c)%31)
                header+="000"+f"{order//8-1:07b}{15-c%2:04b}"
            active=0 if i==8 else 1 if i==4 else (1<<ch)-1
            decay=i%8
            factor=[1,2,3,5,7,10,16,256][decay]
            omitted=(i//8)%3 if decay else 0
            body=header+f"{decay:03b}{factor-1:08b}0{active:0{ch}b}"
            body+=("1"+f"{omitted:05b}") if omitted else "0"
            for c in range(ch):
                if not active&(1<<(ch-1-c)):
                    continue
                peak=max(1,(800 if depth==16 else 90000)//(factor<<omitted))
                initial=rng.randint(-peak,peak)
                average=peak<<(decay+1)
                body+="0"+f"{peak:0{depth}b}"+format(initial%(1<<depth),f"0{depth}b")
                for j in range(n-1):
                    error=0 if j%127==0 or j>=n-10 else rng.randint(-peak,peak)
                    k=max(0,((average>>decay)+1)//2-1).bit_length()
                    value=abs(error)*2-int(error<0)
                    q=value>>k
                    if q<32:
                        body+="1"*q+"0"
                    else:
                        extra=max(1,(q-32).bit_length())
                        body+="1"*32+"0"+f"{extra-1:05b}"+format(q-32,f"0{extra}b")
                    if k:
                        body+=format(value%(1<<k),f"0{k}b")
                    average+=value-(average>>decay)
            frames.append(body+"00")
        # Fill the last packet exactly. Trailing padding at EOF can be
        # mistaken for a partial frame by the reference decoder.
        longest=max(range(len(frames)),key=lambda i:len(frames[i]))
        frames[-1],frames[longest]=frames[longest],frames[-1]
        stride=len(frames[-1])//8
        while True:
            width=(stride*8).bit_length()
            spare=stride*8-6-2*width-len(frames[-1])
            if spare>=0:
                break
            stride+=1
        assert longest%8==0
        assert frames[-1].endswith("0"*10) and spare<=8
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,ch,rate,stride*rate//n,stride,depth,18,depth,mask,0,0,64)
        data=bytearray()
        for i,body in enumerate(frames):
            packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(actual)==70*n and len(ref)==35*n*ch,stem
        if ch<=2:
            assert all(x==ref[j//2*ch+j%ch] for j,x in enumerate(actual)),stem
        else:
            for j in range(0,len(ref),ch):
                l,r,center,lfe,bl,br=ref[j:j+ch]
                k=2*(j//ch)
                assert abs(actual[k]-l-(center+bl)/math.sqrt(2))<1e-7
                assert abs(actual[k+1]-r-(center+br)/math.sqrt(2))<1e-7
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    check_modes(stem+".wma", "lossless-prediction")
    print("WMA Lossless adaptive prediction, inactive channels and indexed seeks OK")
    # Variable-length lossless blocks can span any integral number of
    # minimum units. The last single unit has no explicit size.
    for shift,rate,n,ch in [(1,8000,512,1),(2,8000,512,2),(3,22050,1024,1),(4,44100,2048,2)]:
        stem=f"lossless-units-{shift}"
        units=1<<shift
        frames=[]
        for i in range(35):
            first=1+i%units
            sizes=[first,units-first] if first<units else [units]
            if i%9==0 or i==34:
                sizes=[1]*units
            shared=ch==1 or i%2==0
            body=str(int(shared))
            left=units
            for size in sizes:
                if left>1:
                    if not shared:body+="1"*ch
                    body+=format(size-1,f"0{shift}b")
                left-=size
            body+="101"+format(17,f"0{n.bit_length()}b") if i==17 else "0"
            for j,size in enumerate(sizes):
                length=size*(n>>shift)
                if i%7==2 and j==0 and len(sizes)>1 and size==1:
                    body+="01101100"+"01101100"*(length*ch//2)
                    continue
                reset=j==0 or i%7==2 or i==34
                body+=("100000"+"00000000011111"*ch+"0"*11) if reset else "0"
                body+="0"+"1"*ch+"0"
                for c in range(ch):
                    if i==4:
                        body+="1"+format(23,f"0{length.bit_length()-1}b")
                    else:
                        body+="0"
                    if reset:
                        body+="0"*16+format(i*113+j+c,"016b")
                    for k in range(length-int(reset)):
                        body+="0" if k>=length-12 else ("110" if i==34 else ("10","110","0")[(i+c+j+k)%3])
            frames.append(body+"00")
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=8
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,ch,rate,stride*rate//n,stride,16,18,16,4 if ch==1 else 3,0,0,64+8*shift)
        data=bytearray()
        for i,body in enumerate(frames):
            packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
            assert len(packet)<=stride*8
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(ref)==(35*n-17)*ch and len(actual)==70*n-34
        assert all(x==ref[j//2*ch+j%ch] for j,x in enumerate(actual)),stem
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        print(stem,"variable blocks and seeks OK")

    # Explicit channel masks with unequal boundaries. Even a block
    # assigned to one channel carries both encoded planes.
    for shift in (1,2):
        frames=[]
        for i in range(35):
            if shift==1:
                layout,sizes=[("01010",[512,256,256]),("00101",[512,256,256]),
                              ("01001",[256,512,256]),("00110",[256,512,256])][i%4]
            else:
                # Left and right meet at sample 256 for a shared tail.
                layout,sizes=[("0100100001101",[256,128,128,256]),
                              ("0010100001101",[128,256,128,256])][i%2]
            body=layout+"0"
            for j,length in enumerate(sizes):
                if i%3==0 or i==34:
                    # Use extra reset and padding fields to end on a packet boundary.
                    reset=j==0 or (i==34 and shift==2 and j==1)
                    body+=("100000"+"00000000011111"*2+"0"*11) if reset else "0"
                    body+="1100000" if i==34 and shift==1 and j==0 else "10"
                    for c in range(2):
                        body+=format(1+i*100+10*j+c,"016b")*length
                else:
                    body+="100000"+"00000000011111"*2+"0"*11+"0110"
                    for c in range(2):
                        body+="0"*17+format(100+i*10+j+c,"016b")
                        body+="".join(("10","110","0")[(i+j+c+k)%3] for k in range(length-1))
            frames.append(body+"00")
        stride=(len(frames[-1])+(38 if shift==1 else 36))//8
        width=(stride*8).bit_length()
        fmt=pack("<HHIIHHHHIIII",0x163,2,8000,stride*8000//512,stride,16,18,16,3,0,0,64+8*shift)
        data=bytearray()
        for i,body in enumerate(frames):
            packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
            assert len(packet)<=stride*8 and (i!=34 or len(packet)==stride*8)
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        stem=f"lossless-independent-{shift}"
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=ff("-i",stem+".wav","-f","f32le","-")
        actual=example("pcm",stem+".wav")
        assert len(ref)==35*512*8 and actual==ref,(stem,len(ref),next((i//8 for i,(a,b) in enumerate(zip(actual,ref)) if a!=b),None))
        assert actual==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        print(stem,"independent channel blocks and seeks OK")

    # All but the right channel share a long block. The right channel
    # takes two half blocks. Fill the last packet with short Rice codes.
    for ch,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        frames=[]
        for i in range(20):
            body="01"+"0"+"1"*(ch-2)+"100"
            for j,length in enumerate((512,256,256)):
                body+="100000"+"00000000011111"*ch+"0"*11+"0"+"1"*ch+"0"
                for c in range(ch):
                    body+="0"*17+format(100+i*10+j+c,"016b")
                    if i==19:
                        body+="110"*(length-11)+"0"*10
                    else:
                        body+="".join(("10","110","0")[(i+j+c+k)%3] for k in range(length-1))
            frames.append(body+"00")
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=8
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,ch,8000,stride*8000//512,stride,16,18,16,mask,0,0,72)
        data=bytearray()
        for i,body in enumerate(frames):
            packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        stem=f"lossless-groups-{ch}"
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","1024",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(ref)==20*512*ch and len(actual)==20*512*2
        order=[j for j in range(11) if mask>>j&1]
        for j in range(20*512):
            values=dict(zip(order,ref[j*ch:(j+1)*ch]))
            for side,other in enumerate(((2,4,8,9),(2,5,8,10))):
                value=values[side]+sum(values.get(k,0) for k in other)/math.sqrt(2)
                assert abs(actual[2*j+side]-value)<1e-7,(ch,j,side)
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        print(stem,"unequal surround channel groups OK")

    # A continuous predictor chain crossing read windows and seek points.
    rng=random.Random(43)
    frames=[]
    for i in range(281):
        if i in (31,128,223):
            frames.append("00000000")
            continue
        if i in (65,255):
            frames.append("00011"+"01100"+"10110001"*256+"00")
            continue
        reset=i in (0,152,280)
        body="0000100"
        if reset:
            decay=3 if i==152 else 0
            average=0
            body="001"+"0"*5+"00000000011111"+f"{decay:03b}"+"00000000"+"0100"+"0"*32
        for j in range(512-int(reset)):
            error=rng.randint(-12,12) if i!=280 else (rng.randint(-15,15) if j<500 else 0)
            k=max(0,((average>>decay)+1)//2-1).bit_length()
            value=2*abs(error)-int(error<0)
            body+="1"*(value>>k)+"0"
            if k:
                body+=format(value%(1<<k),f"0{k}b")
            average+=value-(average>>decay)
        frames.append(body+"00")
    stride=(len(frames[-1])+30+7)//8
    width=(stride*8).bit_length()
    spare=stride*8-6-2*width-len(frames[-1])
    assert 0<=spare<=8
    frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
    fmt=pack("<HHIIHHHHIIII",0x163,1,8000,stride*8000//512,stride,16,18,16,4,0,0,64)
    data=bytearray()
    for i,body in enumerate(frames):
        packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
        assert len(packet)<=stride*8,(i,len(packet),stride*8)
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/"chain.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ff("-i","chain.wav","-c","copy","-packet_size","1024","chain.wma")
    ref=array.array("f",ff("-i","chain.wav","-f","f32le","-"))
    actual=array.array("f",example("pcm","chain.wav"))
    assert len(ref)==len(frames)*512
    assert actual[::2]==actual[1::2]==ref
    assert actual.tobytes()==example("pcm","chain.wma")
    example("seek","chain.wav","chain.wma")
    print("WMA Lossless continuation, predictor checkpoints and resets OK")

    # Partially trimmed frames still feed the full predictor history. Cover both
    # position flags, a reset and a partial tail.
    trims={0:13,15:31,65:17,126:510,127:511,152:41,255:9,279:249}
    data=bytearray()
    for i,body in enumerate(frames):
        if i in trims:
            body="111"+f"{i:010b}1{trims[i]:010b}"+body[2:]
        packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
        assert len(packet)<=stride*8
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/"trim.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    ff("-i","trim.wav","-c","copy","-packet_size","1024","trim.wma")
    expected=array.array("f")
    for i in range(len(frames)):
        expected.extend(ref[i*512:(i+1)*512-trims.get(i,0)])
    assert expected.tobytes()==ff("-i","trim.wav","-f","f32le","-")
    actual=array.array("f",example("pcm","trim.wav"))
    assert actual[::2]==actual[1::2]==expected
    assert actual.tobytes()==example("pcm","trim.wma")
    example("seek","trim.wav","trim.wma")
    print("WMA Lossless trimmed duration, predictor history and random seeks OK")

    # Fully suppressed frames leave even the predictor state untouched.
    # Check the following samples against an independent decode.
    off=126*stride
    body="0101"+f"{512:010b}"+frames[126][2:]
    packet="111000"+"0"*width+format(width+len(body),f"0{width}b")+body
    assert len(packet)<=stride*8
    data[off:off+stride]=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
    (root/"drop.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
    reference=array.array("f",ff("-i","drop.wav","-f","f32le","-"))
    assert len(reference)==len(expected)-2
    actual=array.array("f",example("pcm","drop.wav"))
    assert actual[::2]==actual[1::2]==reference
    example("seek","drop.wav")
    print("WMA Lossless fully suppressed predictive frame OK")

    # Recover all predictors before folding to stereo. In particular,
    # an LFE plane can affect other channels even though its mix is zero.
    for channels,mask in [(3,7),(4,51),(5,55),(6,63),(7,319),(8,1599)]:
        stem=f"cross-{channels}"
        depth=16 if channels%2 else 24
        rng=random.Random(774+channels)
        frames=[]
        for i in range(20):
            reset=i%5==0
            body="000"
            if reset:
                body="0010001"+f"{i:04b}110100"
                body+="".join("000"+f"{c+1:07b}"+"1111" for c in range(channels))
                body+="0"*11
                means=[0]*channels
            active="".join("0" if i%5==2 and c==1 else "1" for c in range(channels))
            body+="0"+active+"0"
            for c in range(channels):
                if active[c]=="0":
                    continue
                body+="0"
                if reset:
                    body+="0"*depth+format(c+4,f"0{depth}b")
                for j in range(512-int(reset)):
                    error=rng.randint(-12,12) if i!=19 else (rng.randint(-15,15) if j<496 else 0)
                    k=max(0,means[c]-1).bit_length()
                    value=2*abs(error)-int(error<0)
                    body+="1"*(value>>k)+"0"
                    if k:
                        body+=format(value%(1<<k),f"0{k}b")
                    means[c]=abs(error)
            frames.append(body+"00")
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=12
        frames[-1]=frames[-1][:-12]+"10"*spare+"0"*(12-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,channels,8000,stride*8000//512,stride,depth,18,depth,mask,0,0,64)
        data=bytearray()
        for i,body in enumerate(frames):
            packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
            assert len(packet)<=stride*8
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(ref)==channels*512*20 and len(actual)==2*512*20
        speakers=[1<<i for i in range(11) if mask&(1<<i)]
        for side,route in enumerate((0x314,0x524)):
            extra=[c for c,bit in enumerate(speakers) if bit&route]
            for j,v in enumerate(actual[side::2]):
                start=j*channels
                target=ref[start+side]+sum(ref[start+c] for c in extra)/math.sqrt(2)
                assert abs(target-v)<2e-8,(stem,side,j,target,v)
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
    print("WMA Lossless cross-channel prediction for three through eight speakers OK")
    # High-amplitude 24-bit impulses exercise the prefilter accumulator before
    # the shift. The final reset ends exactly at a packet boundary.
    for mode in ("fixed","fixed-pair","cross","stage","cross-width","stage-width"):
        stem=f"wide-{mode}"
        frames=[]
        cases=range(16) if mode.endswith("-width") else (8192,16384,32767,32768)*2
        for i,weight in enumerate(cases):
            first=7000000 if i<4 else -7000000
            stage="00000000011111"
            if mode.endswith("-width"):
                # One reset per shift. The width field is absent at shift
                # zero. At higher shifts send a nonzero width code.
                first=1024
                field="" if i==0 else format(1,f"0{i.bit_length()}b")
                if mode=="cross-width":
                    seeds="01"+"00" if i==0 else "001"+"000"
                    body="0010001"+"0000"+f"{i:04b}"+"1"+field+seeds+"0"
                else:
                    body="00100001"
                    stage="0000000001"+f"{i:04b}"+"0000"+field+("01" if i==0 else "001")
            elif mode=="cross":
                # Two previous samples, signed 16-bit seeds, no stage seeds.
                body="0010001"+"00001111"+"11110"+f"{weight:016b}"+"0"*16+"0"
            elif mode=="stage":
                # One explicit 17-bit seed for the 16-tap adaptive stage.
                body="00100001"
                stage+="00001111"+f"{weight:017b}"
            else:
                coefficients=[weight] if mode=="fixed" else [weight,16384]
                body="0010100"+f"{len(coefficients)-1:04b}1111"
                body+="".join(f"{k-1:015b}" for k in coefficients)+"0"
            body+=stage+"0"*11+"0100"+"0"*24
            body+=format(first%2**24,"024b")
            # A signed unit residual moves each extreme seed across the
            # 16-bit boundary before the third sample is reconstructed.
            if mode in ("cross","stage") and i in (2,3):
                body+=("110" if i==2 else "10")+"0"*510
            else:
                body+="0"*511
            frames.extend([body+"00","0000100"+"0"*512+"00"])
        # End on a reset so all frames fit the same packet size.
        frames.pop()
        width=max(map(len,frames)).bit_length()
        stride=(6+2*width+max(map(len,frames))+7)//8
        assert width==(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        # Each -1 residual with a zero Rice parameter occupies one extra bit.
        frames[-1]=frames[-1][:-2-spare]+"10"*spare+"00"
        fmt=pack("<HHIIHHHHIIII",0x163,1,8000,stride*8000//512,stride,24,18,24,4,0,0,64)
        data=bytearray()
        for i,body in enumerate(frames):
            packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",stem+".wav","-c","copy",stem+".wma")
        ref=array.array("f",ff("-i",stem+".wav","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wav"))
        assert len(ref)==512*len(frames) and len(actual)==2*len(ref)
        assert actual[::2]==actual[1::2]==ref,mode
        assert actual.tobytes()==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        print(f"WMA Lossless 24-bit {mode} predictor accumulator and seeks OK")
    # A first difference may be one bit wider than either PCM endpoint.
    # The two adaptive stages see a silent history immediately before
    # each step. The final unit-coefficient filter integrates the delta.
    for depth in (16,24):
        for cross in (False,True):
            stem=f"lossless-step-{depth}-{cross}"
            frames=[]
            expected=array.array("f")
            for i in range(19):
                reset=i%3!=1
                sign=1 if (i//3)%2 else -1
                first=sign*3*(1<<(depth-3))
                if reset:
                    body="001010"+str(int(cross))+"0"*8
                    if cross:
                        body+="000011110"
                    body+="0"+"001"+"0000001"*2+"1111"*2+"0"*11
                    body+="0100"+"0"*depth+format(first%(1<<depth),f"0{depth}b")
                else:
                    body="0000100"
                if i%3==0 and i!=18:
                    frames.append(body+"0"*511+"00")
                    expected.extend([sign*0.75]*512)
                    continue
                folded=4*abs(first)-int(first>0)
                body+="0"*(511-int(reset))+"1"*32+"0"
                # Pad the escape integer with leading zeros so the last
                # frame ends flush with its packet.
                size=(folded-32).bit_length()
                size+=(-(6+2*10+len(body)+5+size+2))%8
                body+=f"{size-1:05b}"+format(folded-32,f"0{size}b")+"00"
                frames.append(body)
                expected.extend([sign*0.75]*511+[-sign*0.75])
            stride=(6+20+len(frames[-1]))//8
            assert (stride*8).bit_length()==10
            fmt=pack("<HHIIHHHHIIII",0x163,1,8000,stride*8000//512,stride,depth,18,depth,4,0,0,64)
            data=bytearray()
            for i,body in enumerate(frames):
                packet=f"{i%16:04b}00"+"0"*10+f"{len(body)+10:010b}"+body
                assert len(packet)<=stride*8
                data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
            wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
            (root/(stem+".wav")).write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
            assert ff("-i",stem+".wav","-f","f32le","-")==expected.tobytes(),stem
            ff("-i",stem+".wav","-c","copy",stem+".wma")
            actual=array.array("f",example("pcm",stem+".wav"))
            assert actual[::2]==actual[1::2]==expected,stem
            assert actual.tobytes()==example("pcm",stem+".wma")
            example("seek",stem+".wav",stem+".wma")
    print("WMA Lossless wide first differences across resets and continuations OK")
    # Unequal cascades in the two channels, including orders that leave
    # a partially filled delay line at the first continuation.
    for n,flags,base,peak,depth,joint,mode in [(512,64,1,180,24,False,"plain"),(128,70,23,4000,24,False,"plain"),
                                          (512,64,0,180,16,False,"eight"),
                                          (128,70,0,4000,24,True,"eight"),
                                          (512,64,0,240,16,False,"seed-eight"),
                                          (512,64,1,180,24,False,"late"),
                                          (128,70,1,4000,24,True,"late"),
                                          (512,64,1,180,16,True,"plain"),(128,70,23,4000,24,True,"plain"),
                                          (512,64,1,180,24,False,"cross"),
                                          (512,64,1,180,24,True,"cross"),
                                          (512,64,1,180,24,False,"delta"),
                                          (512,64,1,180,24,True,"delta"),
                                          (512,64,1,180,24,False,"fixed"),
                                          (512,64,1,180,24,True,"both"),
                                          (512,64,1,240,16,False,"seed"),
                                          (512,64,1,450,24,True,"seed-cross")]:
        stem=f"cascade-{n}-{joint}-{mode}"
        rng=random.Random(515)
        frames=[]
        for i in range(32):
            reset=i%4==0
            body="000"
            if reset:
                body="00100100" if joint else "00100000"
                if mode=="cross":
                    body="00100"+str(int(joint))+"1"+f"{i//2:04b}"+"110000"
                elif mode=="delta":
                    body="00101"+str(int(joint))+"0"*10
                elif mode in ("fixed","both"):
                    order=2+i//2
                    shift=8+i//4
                    body="00101"+str(int(joint))+str(int(mode=="both"))
                    body+=f"{order-1:04b}{shift:04b}"
                    body+="".join(format(1+j*3,f"0{shift}b") for j in range(order))
                    if mode=="both":
                        body+="001011010"
                    body+="0"
                elif mode in ("seed","seed-eight"):
                    body="00100001"
                elif mode=="seed-cross":
                    # Six prior stereo pairs for each channel and the
                    # current left value for the right channel.
                    body="0010011"+"00101101"+"1"+"1110"
                    body+="".join(format((37*j-389)%65536,"016b") for j in range(25))
                    body+="1"
                for count in (1+i//4,8-i//4):
                    body+=f"{count-1:03b}"
                    body+="".join(f"{j+base:07b}" for j in range(count))
                    body+="".join(f"{15-j%2:04b}" for j in range(count))
                    if mode.startswith("seed"):
                        for j in range(count):
                            order=8*(j+base+1)
                            width=6+j
                            body+=format(1,f"0{(order-1).bit_length()}b")+f"{width-2:04b}"
                            body+=format(1+j,f"0{width}b")+format((1<<width)-1,f"0{width}b")
                body+="00000000010" if joint and i<16 else "00000000000"
                means=[0,0]
            active="01" if joint and i==5 else "10" if joint and i==10 else "11"
            if mode=="late" and i%4==0:
                active=("01","10","00")[i//4%3]
            body+="0"+active+"0"
            for c in range(2):
                if active[c]=="0":
                    continue
                if (i+c)%3==0:
                    position=(0,n//2,n-1)[i//3%3] if c==0 else (i*13)%n
                    body+="1"+format(position,f"0{n.bit_length()-1}b")
                else:
                    body+="0"
                if reset:
                    initial=-(2**(depth-1)+71) if mode=="plain" and joint and c and i==24 else 0
                    bits=depth+int(joint)
                    body+="0"*depth+format(initial%(1<<bits),f"0{bits}b")
                for j in range(n-int(reset)):
                    error=rng.randint(-100,100) if i!=31 else (rng.randint(-peak,peak) if j<n-12 else 0)
                    k=max(0,means[c]-1).bit_length()
                    value=2*abs(error)-int(error<0)
                    q=value>>k
                    if q>=32:
                        size=max(1,(q-32).bit_length())
                        body+="1"*32+"0"+f"{size-1:05b}{q-32:0{size}b}"
                    else:
                        body+="1"*q+"0"
                    if k:
                        body+=format(value%(1<<k),f"0{k}b")
                    means[c]=abs(error)
            frames.append(body+"00")
        stride=(len(frames[-1])+6+2*len(frames[-1]).bit_length()+7)//8
        width=(stride*8).bit_length()
        spare=stride*8-6-2*width-len(frames[-1])
        assert 0<=spare<=10
        frames[-1]=frames[-1][:-10]+"10"*spare+"0"*(10-spare)
        fmt=pack("<HHIIHHHHIIII",0x163,2,8000,stride*8000//n,stride,depth,18,depth,3,0,0,flags)
        data=bytearray()
        for i,body in enumerate(frames):
            packet=f"{i%16:04b}00"+"0"*width+format(width+len(body),f"0{width}b")+body
            assert len(packet)<=stride*8
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
        wave=b"WAVEfmt "+pack("<I",len(fmt))+fmt+b"data"+pack("<I",len(data))+data
        (root/f"{stem}.wav").write_bytes(b"RIFF"+pack("<I",len(wave))+wave)
        ff("-i",f"{stem}.wav","-c","copy","-packet_size","1024",f"{stem}.wma")
        ref=ff("-i",f"{stem}.wav","-f","f32le","-")
        assert len(ref)==len(frames)*n*2*4
        assert ref==example("pcm",f"{stem}.wav")==example("pcm",f"{stem}.wma")
        example("seek",f"{stem}.wav",f"{stem}.wma")
        print(f"WMA Lossless {depth}-bit stereo cascades, {n} samples, joint={joint}, {mode} OK")

    # Repack 44.1 kHz WMA into superframes. Preserve the v1 stereo
    # channel byte boundaries. Test a silent startup frame and a split
    # first frame with no complete frame in the first packet.
    for version,channels,width,primed in [(1,1,14,True),(1,2,13,True),
            (2,1,14,True),(2,2,13,True),(1,1,14,False),(2,1,14,False),
            (1,2,13,False),(2,2,13,False)]:
        stem=f"reservoir{version}-{channels}-{primed}"
        ff("-f","lavfi","-i","sine=sample_rate=44100:duration=1.1",
           "-ac",str(channels),"-c:a",f"wmav{version}","-b:a","128k",stem+"-source.wav")
        wave=bytearray((root/(stem+"-source.wav")).read_bytes())
        start=wave.index(b"data")+8
        size=int.from_bytes(wave[32:34],"little")
        flag=40 if version==1 else 42
        assert size==743 and wave[flag]==1
        wave[flag]=3
        wave[32:34]=(size+3).to_bytes(2,"little")
        frames=[int.from_bytes(wave[i:i+size],"big") for i in range(start,len(wave),size)]
        split=120 if version==1 and channels==2 else 121
        tail=8*size-split
        padding=16-width
        output=bytearray()
        for i,frame in enumerate(frames+[0]):
            offset=tail+padding-(channels+1 if primed and not i else 0)
            header=((i%16)<<4)+(2 if primed and not i else 1)
            bits=((header<<width)+offset)<<(8*size+padding)
            if i:
                bits|=(frames[i-1] & ((1<<tail)-1))<<(split+padding)
            bits|=frame>>tail
            output+=bits.to_bytes(size+3,"big")
        wave[start:]=output
        wave[start-4:start]=len(output).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (root/(stem+".wav")).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        # For unprimed stereo, the reference tool loses frames on the
        # repacked stream. Compare the unchanged payloads before framing.
        oracle=stem+"-source.wav" if not primed and channels==2 else stem+".wma"
        ref=array.array("f",ff("-i",oracle,"-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wma"))
        assert len(actual)==2*len(ref)//channels and max(ref)>0.05
        assert max(abs(x-ref[i//2*channels+i%channels]) for i,x in enumerate(actual))<0.00002
        assert actual.tobytes()==example("pcm",stem+".wav")
        if not primed:
            assert actual.tobytes()==example("pcm",stem+"-source.wav")
        example("seek",stem+".wav",stem+".wma")
    print("WMA v1/v2 mono and stereo reservoir, PCM and seeks OK")
    # Exercise the two low-rate run/level table pairs, including a
    # mid/side channel with magnitudes greater than 255.
    for version,rate,br in [(1,44100,32),(1,48000,32),(1,48000,80),(2,44100,32),(2,44100,36),
                            (2,44100,48),(2,48000,32),(2,48000,64)]:
        stem=f"low-{version}-{rate}-{br}"
        ff("-f","lavfi","-i",f"aevalsrc=0.1*sin(2*PI*410*t)|0.12*sin(2*PI*620*t):s={rate}:d=1.1",
           "-c:a",f"wmav{version}","-b:a",f"{br}k",stem+".wav")
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=array.array("f",ff("-i",stem+".wma","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wma"))
        assert len(actual)==len(expected) and max(expected)>0.05
        assert max(abs(x-y) for x,y in zip(actual,expected))<0.00002,stem
        example("seek",stem+".wav",stem+".wma")
    # Force several substituted high bands and differential gains.
    # A low-rate encoder can leave every substitution flag clear.
    wave=bytearray((root/"low-2-44100-32.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    for i,offset in enumerate(range(start,len(wave),stride)):
        flags,gains=[("1000",""),("1111","0011"*3),("1010","0111"),("0011","111")][i%4]
        packet="010"+"1001000"+flags+"0101010"+gains+"0"*21+"1010"+"100"*3+"111101"
        wave[offset:offset+stride]=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
    (root/"substitute.wav").write_bytes(wave)
    expected=array.array("f",ff("-i","substitute.wav","-f","f32le","-"))
    actual=array.array("f",example("pcm","substitute.wav"))
    assert max(expected)>0.00001 and len(actual)==len(expected)
    assert max(abs(x-y) for x,y in zip(actual,expected))<0.000001
    example("seek","substitute.wav")
    print("Low-bitrate WMA and high-band noise substitution OK")
    # The 0x0d WMA2 compatibility marker is specific to extended headers.
    for rate,ch,extra in [(8000,1,8),(16000,2,10),(22050,1,10),(44100,2,8),(48000,1,10)]:
        stem=f"extended-vlc-{rate}"
        ff("-f","lavfi","-i",f"anoisesrc=r={rate}:d=1.1:a=0.2:seed=431",
           "-ac",str(ch),"-c:a","wmav2","-b:a","128k",stem+"-base.wav")
        wave=bytearray((root/(stem+"-base.wav")).read_bytes())
        assert wave[36:38]==bytes([10,0]) and wave[42]==1
        del wave[38+extra:48]
        wave[36]=extra
        wave[16]=18+extra
        wave[42]=13
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (root/(stem+".wav")).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=ff("-i",stem+"-base.wav","-f","f32le","-")
        assert expected==ff("-i",stem+".wav","-f","f32le","-")
        actual=example("pcm",stem+".wav")
        assert actual==example("pcm",stem+"-base.wav")==example("pcm",stem+".wma")
        example("seek",stem+".wav",stem+".wma")
        print(stem,"fixed VLC marker OK")
    # An escaped run uses the full frame width even in short blocks.
    # Follow it with two more coefficients so a one-bit error propagates.
    for version,rate,counts in [(1,44100,[25,25,25,25,22]),(2,44100,[25,25,17,15,12]),
                                (2,22050,[23,23,14,10]),(2,8000,[18,18,17]),
                                (2,16000,[22,21,17])]:
        full=2048 if rate==44100 else 1024 if rate==22050 else 512
        width=full.bit_length()-1
        stem=f"escape-v{version}-{rate}"
        ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
           "-c:a",f"wmav{version}","-b:a","128k",stem+"-base.wav")
        wave=bytearray((root/(stem+"-base.wav")).read_bytes())
        if version==2 and full==2048:
            # Six bytes of private data keep flag 13 in variable mode.
            del wave[44:48]
            wave[16]=24
            wave[36]=6
        start=wave.index(b"data")+8
        stride=int.from_bytes(wave[32:34],"little")
        wave[38+2*version]=13 if full==2048 else 5
        for shift in range(1,len(counts)):
            size=format(shift,"03b" if full==2048 else "02b")
            name=stem+f"-{shift}"
            frames=bytearray()
            for i in range(9):
                packet=size*2 if i==0 else ""
                for j in range(1<<shift):
                    packet+=size+"1"+"1001010"+("0000" if rate==16000 else "")+"1"
                    packet+="01010"+"0"*(counts[shift]-1) if version==1 else "0"*counts[shift]
                    packet+="111100000001"+f"{24:09b}{17:0{width}b}"+"0"+"000"*2+"011110"
                frames+=int(packet.ljust(8*stride,"0"),2).to_bytes(stride,"big")
            wave[start:]=frames
            wave[start-4:start]=len(frames).to_bytes(4,"little")
            wave[4:8]=(len(wave)-8).to_bytes(4,"little")
            (root/(name+".wav")).write_bytes(wave)
            ff("-i",name+".wav","-c","copy","-packet_size","512",name+".wma")
            raw=example("pcm",name+".wav")
            assert raw==example("pcm",name+".wma")
            example("seek",name+".wav",name+".wma")
            pcm=array.array("f",raw)[::2]
            assert len(pcm)==8*full and max(pcm)>0.001
            if version==1:
                # Isolate the run width from the legacy exponent-grid ambiguity.
                n=full>>shift
                def sample(t):
                    phase=math.pi*(t+0.5)/n
                    value=sum(m*math.cos((phase+math.pi/2)*(k+20.5))
                              for k,m in enumerate((24,1,1)))
                    return value*math.sin(phase/2)*10**(75/20)*math.sqrt(2/n)/32768
                period=[sample(t)+sample(t+n) for t in range(n)]
                error=max(abs(x-period[(i-full//2+n//2)%n]) for i,x in enumerate(pcm[:-full]))
            else:
                ref=array.array("f",ff("-i",name+".wav","-f","f32le","-"))
                assert len(ref)==len(pcm)
                error=max(abs(x-y) for x,y in zip(pcm,ref))
            print(name,"peak error",error)
            assert error<0.000001
    # Exercise all block sizes down to 128 samples. Use both fresh and reused
    # scale factors, crossing the 128-packet random access checkpoint.
    for rate,counts in [(11025,[20,20,17]),(12000,[20,20,17]),(16000,[22,21,17]),
                        (24000,[23,23,23,14,10]),(44100,[25,25,17,15]),(8000,[18,18,17]),(22050,[23,23,14,10]),(32000,[25,25,16,15,11]),
                        (44100,[25,25,17,15,12]),(48000,[25,25,17,15,12])]:
        stem=f"blocks{rate}-{len(counts)}"
        ff("-f","lavfi","-i",f"anullsrc=r={rate}:cl=mono:d=0.3",
           "-c:a","wmav2","-b:a","128k",stem+"-base.wav")
        wave=bytearray((root/(stem+"-base.wav")).read_bytes())
        start=wave.index(b"data")+8
        size=int.from_bytes(wave[32:34],"little")
        width=3 if len(counts)>4 else 2
        wave[42]=21 if width==3 else 5
        pattern=list(range(len(counts)))+[1,0]
        sequence=pattern*(23 if rate==44100 else 4)
        sizes=[shift for shift in sequence for _ in range(1<<shift)]
        sizes.append(0)
        pos=0
        output=bytearray()
        for shift in sequence:
            packet="0"*(2*width) if pos==0 else ""
            for sub in range(1<<shift):
                packet+=f"{sizes[pos+1]:0{width}b}"+"1"+"1100100"
                packet+="0"*{11025:2,12000:3,16000:4}.get(rate,0)
                if shift:
                    packet+="1" if sub==0 else "0"
                if sub==0:
                    packet+="0"+"100"*(counts[shift]-1)
                packet+=("001" if pos%2 else "000")*32+"011110"
                pos+=1
            output+=int(packet.ljust(size*8,"0"),2).to_bytes(size,"big")
        wave[start:]=output
        wave[start-4:start]=len(output).to_bytes(4,"little")
        wave[4:8]=(len(wave)-8).to_bytes(4,"little")
        (root/(stem+".wav")).write_bytes(wave)
        ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
        expected=array.array("f",ff("-i",stem+".wma","-f","f32le","-"))
        actual=array.array("f",example("pcm",stem+".wma"))
        assert len(actual)==len(expected)*2 and max(expected)>0.01
        error=max(abs(x-expected[i//2]) for i,x in enumerate(actual))
        print(stem,"peak error",error)
        assert error<0.00002,(stem,error)
        assert actual.tobytes()==example("pcm",stem+".wav")
        example("seek",stem+".wav",stem+".wma")
    # Supply our own VC-1 payloads. Use an AVI header as a muxing template
    # since the test encoder does not produce WMV3.
    avi=ff("-f","lavfi","-i","color=s=160x120:r=25","-frames:v","1",
           "-c:v","wmv2","-f","avi","-")
    header=bytearray(avi[:avi.index(b"movi")+4].replace(b"WMV2",b"WMV3"))
    extra=header.index(b"strf")+48
    def chunk(bits):
        payload=int(bits.ljust((len(bits)+7)//8*8,"0"),2).to_bytes((len(bits)+7)//8,"big")
        return b"00dc"+len(payload).to_bytes(4,"little")+payload+bytes(len(payload)%2)
    def predicted(prefix,i):
        # Bilinear 1-MV, RAW skip map, all four MV and CBP books.
        m=i%4
        head=prefix+"001100"+"0000"+"00000"+f"{m:02b}"*2+"110"
        mv=["000000","00000","000","000000000000000"][m]
        motion=(head if m!=1 else prefix+"01001"+head[len(prefix)+6:])+"0"+mv+f"{i%4:02b}"+"1"*79
        zero=["010","01","1","0001"][m]
        mask=["000001","001","00001","01"][m]
        residual=head
        for mb in range(80):
            residual+="0"+zero+mask+"0000011001"+("10111" if mb==0 else "")
            residual+=f"{mb%64:06b}010000"
        # Both axes use four-tap filtering. The third P picture
        # references the accumulated motion and residual above.
        mode="1" if i<4 else "001"
        diagonal=["00010","00100","0011","000000000001"][m]
        cubic=prefix+"001100"+mode+"00000"+f"{m:02b}"*2+"1100"+diagonal
        cubic+=f"{i%4:02b}{(i+1)%4:02b}"+"1"*79
        return motion,residual,cubic
    for profile,tag in [(0x06,"simple"),(0x46,"main"),(0x46,"filtered"),(0x46,"overlap")]:
        header[extra:extra+4]=bytes([profile,0xa9 if tag=="filtered" else 0xa1,0x82 if tag=="overlap" else 0x80,0x0d])
        movie=bytearray(header)
        anchors=[]
        for i,q in enumerate([3,6,8,9,12,19]):
            high=q<=8
            picture="0"*10+f"{q:05b}"+("0000" if high else "11110")
            # Every block carries AC. Only the very first luma coded flag
            # differs from its predictor. Escape widths persist per picture.
            for mb in range(80):
                picture+=("011100" if mb==0 else "00101")+"0"
                for j in range(6):
                    escape=("1111010" if j<4 else "1110011") if high else "0000011"
                    picture+=("1" if j<4 else "00")+escape+"001"
                    if mb==j==0:
                        picture+=("101" if q<8 else "0001")+"11"
                    picture+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}{3+(mb+j)%12:05b}"
            anchors.append(picture)
            movie+=chunk(picture)
            for packet in predicted("001",i):
                movie+=chunk(packet)
            # Compressed and RAW all-skip P pictures.
            movie+=chunk("0010011001"+"1010"+"0"*8+"0000110")
            movie+=chunk("0010011001"+"00000"+"0000110"+"1"*80)
        name=f"vc1-{tag}"
        (root/(name+".avi")).write_bytes(movie)
        ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",36)
        example("seek",name+".wmv")
    # Decode-order anchors followed by B or BI pictures. The AVI mux
    # template marks even dependent pictures as keys, testing header parsing.
    header[extra:extra+4]=bytes.fromhex("46a1801d")
    for case,(fraction,cubic,choice,mode) in enumerate([
            ("000","0",0,"11"),("000","1",2,"11"),
            ("001","1",0,"11"),("010","1",0,"11"),
            ("000","0",1,"010"),("000","0",1,"0110"),
            ("001","0",1,"0111"),("000","0",None,None)]):
        movie=bytearray(header)
        for i,picture in enumerate(anchors):
            movie+=chunk("0001"+picture[3:])
            if choice is None:
                if i:
                    movie+=chunk("00001111111"+picture[3:])
            else:
                movie+=chunk(predicted("001",i)[choice])
                movie+=chunk("0000"+fraction+"001100"+cubic+"00000"*2+"0000110"+mode*80)
        name=f"bidirectional-{case}"
        (root/(name+".avi")).write_bytes(movie)
        ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",11 if choice is None else 18)
        example("seek",name+".wmv")
    # All 21 BFRACTION codes with a moving anchor in both motion precisions.
    for precision in (0,1):
        movie=bytearray(header)
        for code in range(21):
            i=code%len(anchors)
            fraction=f"{code:03b}" if code<7 else "111"+f"{code-7:04b}"
            movie+=chunk("0001"+anchors[i][3:])
            movie+=chunk(predicted("001",i)[2])
            movie+=chunk("0000"+fraction+"001100"+str(precision)+"00000"*2+"0000110"+"11"*80)
        name=f"fractions-{precision}"
        (root/(name+".avi")).write_bytes(movie)
        ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",63)
        example("seek",name+".wmv")
    # First macroblock has explicit forward, backward or dual motion.
    # Direct and one-vector residuals carry an escaped coefficient.
    motion=["00"+"000000"+"00"+mode+("01"+mode)*79 for mode in ("0","10","11")]
    residue="000001"+"0000011001"+"10111"+"000000010000"
    motion.extend(["00"+"010"+"11"+"000000"+"00"+"0111"*79,
                   "10"+residue+"11"*79,"00"+"010"+"0"+residue+"010"*79])
    for case,blocks in enumerate(motion):
        movie=bytearray(header)
        for i,picture in enumerate(anchors):
            movie+=chunk("0001"+picture[3:])
            movie+=chunk(predicted("001",i)[1])
            movie+=chunk("0000000"+"001100"+"1"+"00000"*2+"0000110"+blocks)
        name=f"bidirectional-explicit-{case}"
        (root/(name+".avi")).write_bytes(movie)
        ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",18)
        example("seek",name+".wmv")
    # Switch prediction directions between neighbours. A previous
    # one-direction block contributes to both motion predictor planes.
    header[extra:extra+4]=bytes.fromhex("46a1801d")
    for case in range(4):
        movie=bytearray(header)
        for i,picture in enumerate(anchors):
            movie+=chunk("0001"+picture[3:])+chunk(predicted("001",i)[1 if case==0 else 2])
            bits="0000"+("000","001","010","000")[case]+"0011001"+"00000"*2+"0000110"
            for mb in range(80):
                mode=("0","10","11")[(mb+i)%3]
                if mb%5==4 and case==3:
                    bits+="11"
                elif mb%4==3 or mode=="11":
                    bits+="01"+mode
                else:
                    bits+="00"+"000000"+f"{(mb+i)%4:02b}"+mode
            movie+=chunk(bits)
        name=f"bidirectional-mix{case}"
        (root/(name+".avi")).write_bytes(movie)
        ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",18)
        example("seek",name+".wmv")
    # Exercise non-skipped B macroblocks. Intra and direct modes share the
    # same anchor pair. The split transforms use alternating residual signs.
    for case,(tag,kind) in enumerate([("intra",0),("ac",0),("wide",1),("tall",2),("small",3),("overlap",0)]):
        # ST 421 section 8.4.5.15 disables smoothing in B pictures even
        # with OVERLAP set and a high quantizer on adjacent intra blocks.
        overlap=tag=="overlap"
        header[extra:extra+4]=bytes.fromhex("46a9821d" if overlap else "46a9881d" if kind else "46a9801d")
        movie=bytearray(header)
        for i,pic in enumerate(anchors):
            movie+=chunk("0001"+pic[3:])
            if not i:
                continue
            bits="0000000"+("10011" if overlap else "001100")+"1"+"00000"*2+"0000"+("1"+f"{kind:02b}" if kind else "")+"110"
            first=True
            for mb in range(80):
                if not kind:
                    if mb%5==3:
                        bits+="11"
                        continue
                    bits+="00"+("001101" if tag!="ac" else "111")+str(i%2)
                    if tag=="ac":
                        bits+="11"
                    for j in range(6):
                        bits+=("01"+str((mb+j)%2)) if j%2 else ("1" if j<4 else "00")
                        if tag=="ac":
                            bits+="0000011001"+("10111" if first else "")
                            first=False
                            bits+=f"{(mb+j)%63:06b}{j%2}00101"
                else:
                    bits+="10"+"000001"+("01" if kind==3 else "0")
                    for k in range(4 if kind==3 else 2):
                        bits+="0000011001"+("10111" if first else "")
                        first=False
                        bits+=format((mb+k)%(16 if kind==3 else 32),"06b")+str(mb%2)+"00101"
            movie+=chunk(bits)
        name=f"bidirectional-{tag}"
        (root/(name+".avi")).write_bytes(movie)
        ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",11)
        example("seek",name+".wmv")
    # ST 421 tables 43–45. Cover fixed, edge, bilevel and explicit
    # quantizers on the same P and B residuals. DQUANT=2 implies all
    # four edges, equivalent to DQUANT=1 with DQPROFILE=00.
    for case,dq in enumerate(["0","100010","10100111"+"10110","10111011","11001000","11010001","1111010","1110","010"]):
        header[extra:extra+4]=bytes.fromhex("46a1901d" if case!=8 else "46a1a01d")
        movie=bytearray(header)
        for i in range(3):
            movie+=chunk("0001"+anchors[-1][3:])
            for direct in (False,True):
                bits=("0000000"+"10011"+"1"+"00000"*2 if direct else "001"+"10011"+"1"+"00000")+"0000"+dq+"110"
                for mb in range(80):
                    bits+=("10" if direct else "0010")+"000001"
                    if case==6:
                        bits+=str((mb+i)%2)
                    if case==7:
                        bits+=("000","011","11101011")[(mb+i)%3]
                    bits+="0000011001"+(("10111" if 0<case<8 else "000111") if mb==0 else "")
                    bits+=f"{(mb+i)%64:06b}{mb%2}00101"
                movie+=chunk(bits)
        name=f"bidirectional-dq{case}"
        (root/(name+".avi")).write_bytes(movie)
        ff("-i",name+".avi","-c","copy","-packet_size","512",name+".wmv")
        if case==8:
            assert example("rgb",name+".wmv")==example("rgb","bidirectional-dq1.wmv")
        else:
            compare_video(name+".wmv",9)
        example("seek",name+".wmv")
    # A skipped macroblock still uses a remapped reference. Exercise
    # inversion, signed offsets and clipping before fractional motion.
    header[extra:extra+4]=bytes.fromhex("46a1800d")
    movie=bytearray(header)
    remapped=[]
    for i,(scale,shift) in enumerate([(0,0),(0,40),(1,31),(63,32),(42,13),(20,56)]):
        q=6 if i%2==0 else 19
        primary="001100" if q==6 else "10011"
        mode=["1","01","001","001","000","1"][i]
        fields=primary+"0001"+mode+f"{scale:06b}{shift:06b}"+"00000"+"1000110"
        fields+=("0"+"000"+"00"+"1"*79) if i>=2 else "1"*80
        movie+=chunk(picture)+chunk("001"+fields)
        remapped.append("00"+fields)
    (root/"intensity.avi").write_bytes(movie)
    ff("-i","intensity.avi","-c","copy","-packet_size","512","intensity.wmv")
    compare_video("intensity.wmv",12)
    example("seek","intensity.wmv")
    # Direct B prediction must retain the brightness-adjusted past anchor.
    header[extra:extra+4]=bytes.fromhex("46a1801d")
    movie=bytearray(header)
    for anchor,fields in zip(anchors,remapped):
        movie+=chunk("0001"+anchor[3:])+chunk("001"+fields[2:])
        movie+=chunk("0000000"+"001100"+"1"+"00000"*2+"0000110"+"11"*80)
    (root/"bidirectional-light.avi").write_bytes(movie)
    ff("-i","bidirectional-light.avi","-c","copy","-packet_size","512","bidirectional-light.wmv")
    compare_video("bidirectional-light.wmv",18)
    example("seek","bidirectional-light.wmv")
    header[extra:extra+4]=bytes.fromhex("46a1800d")
    # Mixed one- and four-vector macroblocks. Four luma deltas
    # share a single chroma predictor. Include skipped neighbours.
    mixed_fields=[]
    movie=bytearray(header)
    for i in range(6):
        all_four=i in (2,3)
        mode="100110000" if all_four else "00110001"
        types="1010"+"0"*8 if all_four else "00000"
        fields=mode+types+"00000"+"0000110"
        for mb in range(80):
            four=all_four or mb%3!=2
            skip=mb%5==4
            fields+=("" if all_four else str(int(four)))+str(int(skip))
            if not skip:
                if four:
                    fields+="010" if i<4 else "11"
                    for j in range(4):
                        code=("000000","000011")[i%2]
                        if i>=4 and j==0:
                            code=("00111","01101")[i%2]
                        fields+=code+f"{(i+j+mb)%4:02b}"
                    if i>=4:
                        for k in (0,4,5):
                            fields+="0000011001"+("10111" if mb==k==0 else "")
                            fields+=f"{(mb+k)%64:06b}001111"
                else:
                    fields+="000000"+f"{(i+mb)%4:02b}"
        mixed_fields.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (root/"mixed.avi").write_bytes(movie)
    ff("-i","mixed.avi","-c","copy","-packet_size","512","mixed-vc1.wmv")
    compare_video("mixed-vc1.wmv",12)
    example("seek","mixed-vc1.wmv")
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
            fields+="0"+("001101" if i<2 else "111")+str(i%2)
            if i>=2:
                fields+="11"
            for j in range(6):
                fields+=("01"+str((mb+j)%2)) if j%2 else ("1" if j<4 else "00")
                if i>=2:
                    fields+="0000011001"+("000111" if mb==j==0 else "")
                    fields+=f"{(mb+j)%63:06b}{j%2}00101"
        refresh.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (root/"refresh.avi").write_bytes(movie)
    ff("-i","refresh.avi","-c","copy","-packet_size","512","refresh.wmv")
    compare_video("refresh.wmv",12)
    example("seek","refresh.wmv")
    # Vary the number of intra luma blocks, crossing the threshold
    # for chroma intra coding. Only signal AC prediction with a neighbour.
    partial=[]
    movie=bytearray(header)
    for i,count in enumerate([1,2,3,4,2,3]):
        fields="0101101"+"1010"+"0"*8+"00000"+"0000110"
        for mb in range(80):
            fields+="0"+"010"
            for j in range(4):
                if j<count:
                    fields+="111" if i>=4 else "001101"
                else:
                    fields+="000000"+f"{(mb+j)%4:02b}"
            if count>=2:
                fields+=str(i%2)
            for j in range(6):
                if j<count or (j>=4 and count>=3):
                    fields+="01"+str((mb+j)%2)
                    if i>=4 and j<4:
                        fields+="0000011001"+("000111" if mb==j==0 else "")
                        fields+=f"{(mb+j)%63:06b}{j%2}00101"
        partial.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (root/"partial.avi").write_bytes(movie)
    ff("-i","partial.avi","-c","copy","-packet_size","512","partial.wmv")
    compare_video("partial.wmv",12)
    example("seek","partial.wmv")
    # Frame-level 8x4, 4x8 and 4x4 transforms, including
    # partially coded blocks and both internal edge orientations.
    split_fields=[]
    header[extra:extra+4]=bytes.fromhex("46a9880d")
    movie=bytearray(header)
    # Prefixes indexed by nonempty quadrant masks, in raster order.
    masks={
        4:"01110 01100 00111 01011 01001 011010 0010 01010 011011 01000 0000 00110 0001 01111 1",
        7:"1110 000 1000 1111 1010 00100 10111 1101 00101 1001 11001 0011 11000 10110 01",
        15:"101 110 0010 010 1000 00000 11100 011 00001 0011 11101 0001 10011 10010 1111",
    }
    for kind in (1,2,3):
        for q in (4,7,15):
            fields=f"{q:05b}"+("0" if q<=8 else "")+("1" if q<=12 else "01")
            fields+="00000"+"00001"+f"{kind:02b}"+"110"
            first=True
            for mb in range(80):
                fields+="0"+"010"+"000001"
                if kind==3:
                    pattern=1+mb%15
                    fields+=masks[q].split()[pattern-1]
                    count=pattern.bit_count()
                else:
                    fields+=["0","10","11"][mb%3]
                    count=2 if mb%3==0 else 1
                for k in range(count):
                    fields+="0000011001"
                    if first:
                        fields+=("101" if q<8 else "0001")+"11"
                        first=False
                    fields+=format((mb+k)%(16 if kind==3 else 32),"06b")+str(mb%2)+"00101"
            split_fields.append("00"+fields)
            movie+=chunk(picture)+chunk("001"+fields)
    (root/"split.avi").write_bytes(movie)
    ff("-i","split.avi","-c","copy","-packet_size","512","split.wmv")
    compare_video("split.wmv",18)
    example("seek","split.wmv")
    # Select transform sizes per macroblock and per coded block.
    mb_codes=[
        "11 101110 1011111 00 10110 10101 01 100 10100 1011110001 101111001 101111011 101111000000 101111000001 10111100001 101111010",
        "110 0110 0011 0111 1111 1110 000 010 10 0010100 0010001 001011 001001 00100001 0010101 00100000",
        "110 000 1110 00101 010 011 0011 1111 10 0010000001 00100001 001001 00100000001 001000001 0010001 00100000000",
    ]
    block_codes=[
        "11 10001 10000 00 10010 10011 01 101",
        "11 1000 1001 011 000 001 101 010",
        "01 100 1011 1010 110 111 000 001",
    ]
    changing=[]
    movie=bytearray(header)
    for rate,q in enumerate((4,7,15)):
        fields=f"{q:05b}"+("0" if q<=8 else "")+("1" if q<=12 else "01")
        fields+="00000"+"00000"+"110"
        first=True
        for mb in range(80):
            code=mb%16
            fields+="0"+"010"+"11"+mb_codes[rate].split()[code]
            for j in range(6):
                choice=code%8
                if j and code<8:
                    choice=(choice+j)%8
                    fields+=block_codes[rate].split()[choice]
                if choice==7:
                    fields+=masks[q].split()[-1]
                    count=4
                elif j and code>=8 and choice:
                    fields+="0"
                    count=2
                else:
                    count=2 if choice in (3,6) else 1
                for k in range(count):
                    fields+="0000011001"
                    if first:
                        fields+=("101" if q<8 else "0001")+"11"
                        first=False
                    fields+=f"{(mb+j+k)%16:06b}{mb%2}00101"
        changing.append("00"+fields)
        movie+=chunk(picture)+chunk("001"+fields)
    (root/"changing.avi").write_bytes(movie)
    ff("-i","changing.avi","-c","copy","-packet_size","512","changing.wmv")
    compare_video("changing.wmv",6)
    example("seek","changing.wmv")
    # All four extended ranges, signed literal motion, edge pullback
    # and explicit hybrid prediction in skipped macroblocks.
    header[extra:extra+4]=bytes.fromhex("46a1c00d")
    displacements=[]
    movie=bytearray(header)
    for r,(code,kx,ky) in enumerate([("0",9,8),("10",10,9),("110",12,10),("111",13,11)]):
        # Insert MVRANGE after PQINDEX in the last intra fixture.
        movie+=chunk(picture[:15]+code+picture[15:])
        dx,dy=[(51,-38),(-76,43),(320,-180),(-514,269)][r]
        bits="00101001"+code+"1"+"00000"+"0000110"
        vectors={}
        for y in range(8):
            for x in range(10):
                top=vectors.get((x,y-1),(0,0))
                left=vectors.get((x-1,y),(0,0))
                side=vectors.get((x+1 if x<9 else x-1,y-1),(0,0))
                pred=[sorted(t)[1] for t in zip(top,left,side)] if y else left
                pred=tuple(max(-60-64*p,min(64*(limit-p)-4,v))
                           for v,p,limit in zip(pred,(x,y),(10,8)))
                if x==y==0:
                    bits+="0"+"0000100100110"+format(dx%(1<<kx),f"0{kx}b")+format(dy%(1<<ky),f"0{ky}b")
                    pred=(dx,dy)
                else:
                    bits+="1"
                    if x and y and any(sum(abs(a-b) for a,b in zip(pred,v))>32 for v in (top,left)):
                        bits+=str(r%2)
                        pred=top if r%2 else left
                vectors[x,y]=pred
        movie+=chunk(bits)
        displacements.append("00"+bits[3:])
    (root/"extended.avi").write_bytes(movie)
    ff("-i","extended.avi","-c","copy","-packet_size","512","extended.wmv")
    compare_video("extended.wmv",8)
    example("seek","extended.wmv")
    # Advanced profile sequence, entry point and progressive pictures.
    # Start code emulation prevention applies independently to each unit.
    def unit(kind,bits):
        bits+="1"
        payload=int(bits.ljust((len(bits)+7)//8*8,"0"),2).to_bytes((len(bits)+7)//8,"big")
        out=bytearray([0,0,1,kind])
        for byte in payload:
            if out[-2:]==bytes(2) and byte<4:
                out.append(3)
            out.append(byte)
        return out
    sequence=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"00001000")
    entry=unit(14,"0100010000011000")
    progressive=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"01001000")+entry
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
                coefficients+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}{3+(mb+j)%12:05b}"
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
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
    # FCM=10. Alternate raw transform flags with compressed all-frame
    # and all-field planes. Mix prediction and both kinds of filtering.
    inter_sequence=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"01001000")
    inter_anchors=[]
    for name,entry_bits in [("fieldtx","0100010000011000"),("field-filter","0100110000011000"),
                            ("field-overlap","0100010000111000"),("field-both","0100110000111000")]:
        stream=inter_sequence+unit(14,entry_bits)
        for i in range(8):
            raw=i%2==0
            field_bits="00000" if raw else ("1010" if i%4==1 else "0010")+"0"*8
            packet="1011010"+"10011"+field_bits+"00000"+"11110"
            for mb in range(80):
                packet+=(str((mb+i//2)%2) if raw else "")
                packet+=("011100" if mb==0 else "00101")+str(int(mb%3!=0))
                for j in range(6):
                    packet+=("01"+str(mb%2) if j%2==0 else ("1" if j<4 else "00"))+"0000011001"
                    if mb==j==0:
                        packet+="000111"
                    packet+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}00101"
            if name=="fieldtx":
                inter_anchors.append(packet)
            stream+=unit(13,packet)
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8)
        example("seek",name+".wmv")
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
                stream+=unit(13,"10010"+"10011"+"0"+light+skip+"0"*9+"110"+("1"*80 if raw else ""))
            elif i:
                direct=("1010" if mode=="D" else "0010")+"0"*8
                mv={"D":"","F":"0","B":"10","M":"11"}[mode]
                stream+=unit(13,"101010"+"10011"+"000"+"0"+direct+skip+"0"*11+"110"+(("1" if raw else "")+mv)*80)
        name="iskip"+mode
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",16 if mode in ("P","L") else 15)
        example("seek",name+".wmv")
    # Interlaced frame P motion with alternating horizontal and vertical
    # quarter-sample differences, including the top and bottom borders.
    for book in range(4):
        stream=inter_sequence+entry
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            bits="100"+str(i%2)+"0"+"10011"+"00"+"00000"+f"{book:02b}"*2+"00000"+"110"
            for mb in range(80):
                if (i<2 and mb) or (i>=4 and mb%4==0):
                    bits+="1"
                else:
                    bits+="0"+("00","000101","1010","1")[book]
                    axis=(i+mb)%2
                    bits+=(("101","111","010","1101"),("00","110","10","011"))[axis][book]+str(int((mb+i)%4>=2))
            stream+=unit(13,bits)
        name=f"imv{book}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",16)
        example("seek",name+".wmv")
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
                bits="101010"+"10011"+"000"+"0"+"0010"+"0"*8+"00000"+"0"*11+"110"
                for mb in range(80):
                    skip=mb%5==2
                    bits+=("1" if skip else "000")+("0" if mode=="backward" else "10")
                    if not skip:
                        bits+=("101","00")[(mb+i)%2]+str(int((mb+i)%4>=2))
            else:
                continue
            stream+=unit(13,bits)
        name="ibmv-"+mode
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",24 if mode=="direct" else 15)
        example("seek",name+".wmv")
        # Reuse the exact motion stream with the interlaced loop filter.
        # The last eight luma rows fall outside the visible 120 lines.
        filtered=inter_sequence+unit(14,"0100110000011000")+stream[len(inter_sequence+entry):]
        name+="-filter"
        (root/(name+".vc1")).write_bytes(filtered)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",24 if mode=="direct" else 15)
        example("seek",name+".wmv")
    # All four 2MVBP tables. Section 10.7.3.7 ignores FASTUVMC
    # for interlaced frame motion, including the second prediction.
    for book,patterns in enumerate([("10","01","00","11"),("1","00","010","011"),
                                    ("010","00","011","1"),("1","011","010","00")]):
        stream=inter_sequence+unit(14,"0100000000011000")
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            if i:
                bits="101010"+"10011"+"000"+"0"+"0010"+"0"*8+"00000"+"0"*7+f"{book:02b}"+"00110"
                for mb in range(80):
                    mask=(mb+i)%4
                    bits+="00011"+patterns[mask]
                    if mask&2:
                        bits+="101"+str(i%2)
                    if mask&1:
                        bits+="00"+str((mb//3)%2)
                stream+=unit(13,bits)
        name=f"ipair{book}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
        if book==0:
            alt=inter_sequence+entry+stream[len(inter_sequence+entry):]
            (root/"fast-pair.vc1").write_bytes(alt)
            ff("-r","25","-f","vc1","-i","fast-pair.vc1","-c","copy","-packet_size","512","fast-pair.wmv")
            assert example("rgb","fast-pair.wmv")==example("rgb",name+".wmv")
            example("seek","fast-pair.wmv")
    # All eight interlaced CBPCY tables, frame and field residuals.
    for case,code in enumerate(["010010011","001001","101001","0011","01101","1101","011","111"]):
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
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",16)
        example("seek",name+".wmv")
    # Split transforms and direct B prediction with frame and field corrections.
    for filtered in (False,True):
        for kind in (1,2,3):
            stream=inter_sequence+unit(14,"0100110001011000" if filtered else "0100010001011000")
            for i,packet in enumerate(inter_anchors):
                stream+=unit(13,packet)
                bits="10010"+"10011"+"00"+"00000"+"0"*9+"1"+f"{kind:02b}"+"110"
                for mb in range(80):
                    bits+="0"+("10001" if i%2==0 else "10000")+"010010011"
                    bits+="1111" if kind==3 else "0"
                    for sub in range(4 if kind==3 else 2):
                        bits+="0000011001"+("000111" if mb==sub==0 else "")
                        bits+=f"{(mb+i+sub)%(16 if kind==3 else 32):06b}{(mb+i+sub)%2}00101"
                stream+=unit(13,bits)
            name=f"isplit{kind}-{filtered}"
            (root/(name+".vc1")).write_bytes(stream)
            ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
            compare_video(name+".wmv",16)
            example("seek",name+".wmv")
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
    (root/"ibres.vc1").write_bytes(stream)
    ff("-r","25","-f","vc1","-i","ibres.vc1","-c","copy","-packet_size","512","ibres.wmv")
    compare_video("ibres.wmv",15)
    example("seek","ibres.wmv")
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
                stream+=unit(13,"101010"+"10011"+"000"+"0"+"1010"+"0"*8+"00000"+"0"*11+"110"+"011"*80)
            else:
                stream+=unit(13,"101010"+"10011"+"000"+"0"+("1010"+"0"*8)*2+"0"*11+"110")
        name=f"mixedtwo{variant}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",24)
        example("seek",name+".wmv")
    # Forward, backward, switch directions between fields, interpolated and direct.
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
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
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
            stream+=unit(13,"101010"+"10011"+"000"+"0"+"1010"+"0"*8+"00000"+"0"*11+"110"+"011"*80)
        name=f"interquad{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",24)
        example("seek",name+".wmv")
    # Intra refresh in P and B frames, frame and field transforms,
    # with and without neighboring skipped blocks and AC prediction.
    for variant in range(16):
        case=variant%8
        coded=variant<8
        stream=inter_sequence+unit(14,"0100100000011000" if case%2 else "0100000000011000")
        for i,packet in enumerate(inter_anchors):
            stream+=unit(13,packet)
            if case>=4 and not i:
                continue
            bits="10010"+"10011"+"00"+"00000"+"0"*9+"110" if case<4 else "101010"+"10011"+"000"+"0"+"0010"+"0"*8+"00000"+"0"*11+"110"
            first=True
            for mb in range(80):
                if case%4>=2 and (mb+i)%3==1:
                    bits+="1"+("0" if case>=4 else "")
                    continue
                bits+="010111"+str(case%2)+("11" if coded else "0")+str(i%2)
                for j in range(6):
                    bits+=("01"+str((mb+j)%2)) if j%2 else ("1" if j<4 else "00")
                    if not coded:
                        continue
                    bits+="0000011001"+("000111" if first else "")+f"{(mb+j)%63:06b}{j%2}00101"
                    first=False
            stream+=unit(13,bits)
        name=f"interrefresh{variant}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",16 if case<4 else 15)
        example("seek",name+".wmv")
    # FCM=11. Distinct top and bottom AC patterns reveal parity swaps.
    # BI pairs are coded after their following reference.
    for name in ("fpair","fbottom","fref","fbi"):
        seq_flags="11001000" if name=="fbottom" else "01001000"
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+seq_flags)
        stream+=unit(14,"0101110000011000" if name=="fref" else "0100010000011000")
        for i in range(8):
            prefix={"fbottom":"110000010","fref":"110001001"}.get(name,"1100010")
            if name=="fbi" and i and i%2==0:
                prefix="1111110000"
            for field in range(2):
                bits=(prefix if field==0 else "")+"10011"+"00000"+"11110"
                for mb in range(40):
                    bits+=("011100" if mb==0 else "00101")+"0"
                    for j in range(6):
                        bits+=("1" if j<4 else "00")+"0000011001"
                        if mb==j==0:
                            bits+="000111"
                        bits+=f"{(mb+5*j+i+field*19)%63:06b}{(mb+i+j+field)%2}00101"
                stream+=unit(13-field,bits)
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8)
        example("seek",name+".wmv")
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
                quant_picture+=("01"+str((mb+j)%2) if j%2==0 else ("1" if j<4 else "00"))+"0000011001"
                if mb==j==0:
                    quant_picture+="10111"
                quant_picture+=f"{(mb+5*j+i)%63:06b}{(mb+i+j)%2}00101"
        stream+=unit(13,quant_picture)
    (root/"quant.vc1").write_bytes(stream)
    ff("-r","25","-f","vc1","-i","quant.vc1","-c","copy","-packet_size","512","quant.wmv")
    compare_video("quant.wmv",5)
    example("seek","quant.wmv")
    intensity=sequence+entry
    for fields in remapped:
        intensity+=unit(13,picture)+unit(13,fields)
    (root/"light.vc1").write_bytes(intensity)
    ff("-r","25","-f","vc1","-i","light.vc1","-c","copy","-packet_size","512","light.wmv")
    compare_video("light.wmv",12)
    example("seek","light.wmv")
    mixed=sequence+unit(14,"0100110000011000")
    for fields in mixed_fields:
        mixed+=unit(13,picture)+unit(13,fields)
    (root/"four.vc1").write_bytes(mixed)
    ff("-r","25","-f","vc1","-i","four.vc1","-c","copy","-packet_size","512","four.wmv")
    compare_video("four.wmv",12)
    example("seek","four.wmv")
    pintra=sequence+unit(14,"0100110000111000")
    for fields in refresh:
        pintra+=unit(13,picture)+unit(13,fields)
    (root/"pintra.vc1").write_bytes(pintra)
    ff("-r","25","-f","vc1","-i","pintra.vc1","-c","copy","-packet_size","512","pintra.wmv")
    compare_video("pintra.wmv",12)
    example("seek","pintra.wmv")
    parts=sequence+unit(14,"0100110000111000")
    for fields in partial:
        parts+=unit(13,picture)+unit(13,fields)
    (root/"parts.vc1").write_bytes(parts)
    ff("-r","25","-f","vc1","-i","parts.vc1","-c","copy","-packet_size","512","parts.wmv")
    compare_video("parts.wmv",12)
    example("seek","parts.wmv")
    small=sequence+unit(14,"0100110001011000")
    for fields in split_fields:
        small+=unit(13,picture)+unit(13,fields)
    (root/"small.vc1").write_bytes(small)
    ff("-r","25","-f","vc1","-i","small.vc1","-c","copy","-packet_size","512","small.wmv")
    compare_video("small.wmv",18)
    example("seek","small.wmv")
    adaptive=sequence+unit(14,"0100110001011000")
    for fields in changing:
        adaptive+=unit(13,picture)+unit(13,fields)
    (root/"adaptive.vc1").write_bytes(adaptive)
    ff("-r","25","-f","vc1","-i","adaptive.vc1","-c","copy","-packet_size","512","adaptive.wmv")
    compare_video("adaptive.wmv",6)
    example("seek","adaptive.wmv")
    extended=sequence+unit(14,"01000110000110000")
    for displacement in displacements:
        extended+=unit(13,picture)+unit(13,displacement)
    (root/"far.vc1").write_bytes(extended)
    ff("-r","25","-f","vc1","-i","far.vc1","-c","copy","-packet_size","512","far.wmv")
    compare_video("far.wmv",8)
    example("seek","far.wmv")
    (root/"overlap.vc1").write_bytes(overlap)
    ff("-r","25","-f","vc1","-i","overlap.vc1","-c","copy","-packet_size","512","overlap.wmv")
    compare_video("overlap.wmv",8)
    example("seek","overlap.wmv")
    (root/"advanced.vc1").write_bytes(movie)
    ff("-r","25","-f","vc1","-i","advanced.vc1","-c","copy","-packet_size","512","advanced.wmv")
    compare_video("advanced.wmv",48)
    example("seek","advanced.wmv")
    filtered=sequence+unit(14,"0100110000011000")+movie[len(sequence)+len(entry):]
    (root/"filtered.vc1").write_bytes(filtered)
    ff("-r","25","-f","vc1","-i","filtered.vc1","-c","copy","-packet_size","512","filtered.wmv")
    compare_video("filtered.wmv",48)
    example("seek","filtered.wmv")
    (root/"fcm.vc1").write_bytes(progressive)
    ff("-r","25","-f","vc1","-i","fcm.vc1","-c","copy","-packet_size","512","fcm.wmv")
    compare_video("fcm.wmv",40)
    compare_video("fcm.vc1",40)
    example("seek","fcm.wmv")
    (root/"interlace.vc1").write_bytes(interlaced)
    ff("-r","25","-f","vc1","-i","interlace.vc1","-c","copy","-packet_size","512","interlace.wmv")
    compare_video("interlace.wmv",15)
    compare_video("interlace.vc1",15)
    example("seek","interlace.wmv")
    # Independently quantized fields, alternating field order and partial final rows.
    fields=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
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
    for i in range(8):
        fields+=unit(13,"11000"+str(i%2)+"010"+field_body(2*i))
        fields+=unit(12,field_body(2*i+1))
        if i:
            fields+=unit(13,"11111"+str(i%2)+"010000"+field_body(2*i+3))
            fields+=unit(12,field_body(2*i+4))
    (root/"fields.vc1").write_bytes(fields)
    ff("-r","25","-f","vc1","-i","fields.vc1","-c","copy","-packet_size","512","fields.wmv")
    compare_video("fields.wmv",15)
    compare_video("fields.vc1",15)
    example("seek","fields.wmv")
    # I/P field pairs use a half-line parity offset even at zero motion.
    # Cross both field orders and rounding controls with every 1-MV table.
    ip=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
    for i in range(16):
        ip+=unit(13,"11001"+str(i%2)+f"0{(i//2)%2}0"+field_body(i))
        mode=["1","1","11","11","10","011","001","1001"][i%8]
        quant="01001" if i<8 else "10011"
        ip+=unit(12,quant+"001"+f"{i%8:03b}"+"0"*5+"110"+mode*40)
    (root/"ip.vc1").write_bytes(ip)
    ff("-r","25","-f","vc1","-i","ip.vc1","-c","copy","-packet_size","512","ip.wmv")
    compare_video("ip.wmv",16)
    example("seek","ip.wmv")
    # Two-reference P fields with the dominant and alternate predictor.
    for case in range(8):
        distance=["00","01","10","110"][case%4]
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0101010000011000")
        order=str(case%2)+"010"
        stream+=unit(13,"11000"+order+distance+field_body(1))+unit(12,field_body(2))
        for i in range(8):
            for j in range(2):
                prefix="11011"+order+distance if j==0 else ""
                head="1001111"+f"000{i:03b}000110"
                alt=["10","00","11","11","00","01","1","10"][i]
                dx=["1100","011","0100","000","0101","1101","001","11"][i]
                body="".join(("001"+alt if (mb+i+j)%3==0 else "1") if case<2 else ("001"+dx+str((i+j+mb//5)%2)) for mb in range(40))
                if case>=4:
                    body="".join("001"+(alt if mb%3==1 else dx+str((mb+i)%2)) for mb in range(40))
                stream+=unit(13-j,prefix+head+body)
        name=f"tworef-{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",9)
        example("seek",name+".wmv")
    # A P first field reads the previous woven anchor. A P second
    # field can refer to that anchor or the newly decoded first field.
    for case in range(4):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
        order=str(case%2)+"010"
        for i in range(8):
            kind=[0,2,3,3][i%4]
            for j in range(2):
                prefix="11"+f"{kind:03b}"+order if not j else ""
                if kind & (2>>j):
                    body="100110"+str(case//2)+"1"+"0"*8+"110"+"001101"+str(i%2)+"1"*39
                else:
                    body=field_body(2*i+j)
                stream+=unit(13-j,prefix+body)
        name=f"ppair-{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8)
        example("seek",name+".wmv")
    # MBMODE 4 in the second field. Cycle all eight mode and CBP
    # tables and mix uncoded predictions with coded luma blocks.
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
    for filtered in (False,True):
        for kind in range(4):
            stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")
            stream+=unit(14,"0100110001011000" if filtered else "0100010001011000")
            for i in range(8):
                stream+=unit(13,"11001"+str(i%2)+"010"+field_body(i))
                header="10011001"+f"{i:03b}00{i:03b}1{kind:02b}110"
                stream+=unit(12,header+field_residual(i,kind))
            name=f"pfield-residual-{kind}-{filtered}"
            (root/(name+".vc1")).write_bytes(stream)
            ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
            compare_video(name+".wmv",8)
            example("seek",name+".wmv")
    # Accumulate signed motion along each axis. Exercise both precisions,
    # FASTUVMC after the field offset, and moving blocks with residuals.
    for variant in range(16):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0100"+str(int(variant%8>=4))+str(variant//8)+"0000011000")
        for i in range(8):
            stream+=unit(13,"11001"+str(i%2)+"010"+field_body(i))
            quant="01001" if variant%4<2 else "10011"
            head=quant+"001"+f"{i:03b}{i%4:02b}000110"
            mode=["001","01","0","1011","011","10","0001","101"][i]
            delta=[["101","111","010","1101"],["00","110","10","011"]][variant%2][i%4]
            body="".join(mode+delta+str((mb//5+i)%2) for mb in range(40))
            if variant%8>=4:
                both=["0001","0001","101","100","00","11","01","0"][i]
                body=""
                for mb in range(40):
                    motion=delta+str((mb//5+i)%2)
                    body+=both+motion+"010010011"+"0000011001"+("000111" if mb==0 else "")
                    body+=f"{(mb+i)%64:06b}{(mb+i)%2}00101"
            stream+=unit(12,head+body)
        name=f"pmotion-{variant}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8)
        example("seek",name+".wmv")
    # Intra macroblocks in separately coded P and B fields. Cycle the
    # eight 1-MV tables, alternate AC prediction and omit raw direction
    # flags on intra macroblocks even with a raw FORWARDMB plane.
    for case in range(8):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+ (unit(14,"0100110000011000") if case%4>=2 else entry)
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            if case>=4:
                stream+=unit(13,"11000"+order+field_body(2*i))+unit(12,field_body(2*i+1))
                if not i:
                    continue
            else:
                stream+=unit(13,"11001"+order+field_body(i))
            mode=["0000","0000","1000","1010","010","010","0000","1000"][i]
            plain=["1","1","11","11","10","011","001","1001"][i]
            body=("100111"+"00000"+f"{i:03b}"+"0"*6 if case>=4 else "10011001"+f"{i:03b}"+"0"*5)+"110"
            first=True
            for mb in range(40):
                if case%4>=2 and mb%3==1:
                    body+=plain+("1" if case>=4 else "")
                    continue
                body+=mode+str(case%2)+str(i%2)+("1" if case%2 else "")
                for j in range(6):
                    body+=("01"+str((mb+j)%2)) if j%2 else ("1" if j<4 else "00")
                    if case%2:
                        body+="0000011001"+("000111" if first else "")+f"{(mb+j)%63:06b}{j%2}00101"
                        first=False
            if case>=4:
                stream+=unit(13,"11100"+order+"000"+body)
            stream+=unit(12,body)
        name=f"fieldrefresh{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8 if case<4 else 15)
        example("seek",name+".wmv")
    # Direct B/B, B/BI and BI/B fields. Independently code each
    # FORWARDMB map and alternate the field order on every anchor.
    pairs=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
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
                body="100111"+mask+f"{i:03b}"+"0"*6+"110"+(mode+("0" if raw else "")+"10")*40
                if (kind,j) in ((5,1),(6,0)):
                    body=field_body(i+5)
                pairs+=unit(13-j,(head if j==0 else "")+body)
    (root/"bfields.vc1").write_bytes(pairs)
    ff("-r","25","-f","vc1","-i","bfields.vc1","-c","copy","-packet_size","512","bfields.wmv")
    compare_video("bfields.wmv",15)
    example("seek","bfields.wmv")
    # Explicit B directions with no residual or differential motion.
    for label,direction in [("forward","1"),("backward","00"),("interp","0110"),("mixed","")]:
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream+=unit(13,"11000"+order+field_body(2*i))+unit(12,field_body(2*i+1))
            if i:
                quant="10011" if i<4 else "01001"
                modes=("1"+direction)*40 if direction else ("11"+"100"+"10110"+"100")*10
                body=quant+"1"+"00000"+"0"*9+"110"+modes
                stream+=unit(13,"11100"+order+"000"+body)+unit(12,body)
        name="bfields-"+label
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
    # Irregular direct maps exercise dominant field selection, including
    # opposite-parity ties and the rightmost predictor fallback.
    for case in range(8):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream+=unit(13,"11000"+order+field_body(2*i))+unit(12,field_body(2*i+1))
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
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
    # Tables 132–139. Alternate the selected reference parity and
    # keep independent forward/backward prediction histories.
    altbooks=[["11010","0110"],["11101","1000"],["00010","10101"],["10110","1001"],["111001","0110"],["0010","11111"],["01110","0000"],["0010","0001"]]
    diffbooks=[["1100","1111"],["011","1111"],["0100","1011"],["000","011"],["0101","1101"],["1101","1001"],["001","0100"],["11","010"]]
    for variant in range(16):
        case=variant%8
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0100000000011000")
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream+=unit(13,"11000"+order+field_body(2*i))+unit(12,field_body(2*i+1))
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
                        body+=(altbooks if variant>=8 and mb%7==0 else diffbooks)[book][axis]+str((mb+i+j+d)%2)
                stream+=unit(13-j,("11100"+order+"000" if not j else "")+body)
        name=f"bmov{variant}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
    # P/I, P/P and I/P anchors in both orders. Vary the temporal
    # fraction, vector precision and reference parity.
    for variant in range(16):
        case=variant%8
        precision="01" if variant>=8 else "1"
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0100000000011000")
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
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
    # Four-vector fields and adjacent one-vector blocks at the right edge.
    for case in range(8):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0100000000011000")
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
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8)
        example("seek",name+".wmv")
    for case in range(8):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0100000000011000")
        for i in range(8):
            order=str(i%2)+f"0{(i//2)%2}0"
            stream+=unit(13,"11000"+order+field_body(2*i))+unit(12,field_body(2*i+1))
            if not i:
                continue
            for j in range(2):
                body="10011"+"000"+"00000"+"0"*11+"110"
                for mb in range(40):
                    direction=str(case%2 if case<4 else (mb+i+j)%2)
                    four=case<6 or (mb+i)%3!=1
                    body+=("01001"+direction+"10") if four else ("011"+direction+("" if direction=="1" else "0"))
                    for d in range(4 if four else 1):
                        axis=case//2 if case<4 else (i+j+d+case)%2
                        body+=("1100","1111")[axis]+str((mb+i+j+d)%2)
                stream+=unit(13-j,("11100"+order+"000" if not j else "")+body)
        name=f"bfour{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",15)
        example("seek",name+".wmv")
    # Field-specific intensity compensation applied to current and previous anchors.
    for case in range(6):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
        for i in range(8):
            order=str(case%2)+f"0{(i//2)%2}0"
            stream+=unit(13,"11001"+order+field_body(i))
            top=f"{[20,44,0,32][i%4]:06b}{(i*7)%64:06b}"
            bottom=f"{[32,0,40,16][i%4]:06b}{(i*9)%64:06b}"
            intensity=("00"+top,"01"+bottom,"1"+top+bottom)[case//2]
            body="1001100"+"0001"+"1"+intensity+"0"*8+"110"+"1"*40
            stream+=unit(12,body)
        name=f"icfield{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8)
        example("seek",name+".wmv")
    for case in range(6):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+entry
        for i in range(8):
            order=str(case%2)+f"0{(i//2)%2}0"
            if not i%2:
                stream+=unit(13,"11000"+order+field_body(2*i))+unit(12,field_body(2*i+1))
                continue
            top=f"{[20,44,0,32][i//2]:06b}{(i*7)%64:06b}"
            bottom=f"{[32,0,40,16][i//2]:06b}{(i*9)%64:06b}"
            intensity=("00"+top,"01"+bottom,"1"+top+bottom)[case//2]
            body="1001101"+"0001"+"1"+intensity+"0"*8+"110"+"1"*40
            stream+=unit(13,"11011"+order+body)
            stream+=unit(12,"10011011"+"0"*8+"110"+"1"*40)
        name=f"icprev{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",8)
        example("seek",name+".wmv")
    # Each B field restarts the escape lengths. A second forward field
    # must read the first field after its residual has been added.
    for filtered in (False,True):
        for label,direction in [("direct","010"),("forward","1"),("backward","00"),("interp","0110")]:
            stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")
            stream+=unit(14,"0100110001011000" if filtered else "0100010001011000")
            for i in range(9):
                order=str(i%2)+"010"
                stream+=unit(13,"11000"+order+field_body(i))+unit(12,field_body(i+1))
                if i:
                    for j in range(2):
                        idx=(i+j)%8
                        kind=idx%4
                        prefix="11100"+order+"000" if j==0 else ""
                        head="10011100000"+f"{idx:03b}000{idx:03b}1{kind:02b}110"
                        stream+=unit(13-j,prefix+head+field_residual(idx,kind,direction))
            name=f"bfield-residual-{label}-{filtered}"
            (root/(name+".vc1")).write_bytes(stream)
            ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
            compare_video(name+".wmv",17)
            example("seek",name+".wmv")
    # Mixed-MV field headers select a separate set of MBMODE tables and
    # carry a four-vector pattern selector even for one-vector blocks.
    for bidir in (False,True):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0100000000011000")
        for i in range(8+int(bidir)):
            order=str(i%2)+"010"
            stream+=unit(13,("11000" if bidir else "11001")+order+field_body(i))
            if bidir:
                stream+=unit(12,field_body(i+1))
                if not i:
                    continue
            for j in range(1+int(bidir)):
                idx=(i+j)%8
                prefix="11100"+order+"000" if bidir and not j else ""
                mode=["0100101","10011000" if bidir else "100110000"][idx%2]
                head=mode[:5]+("" if bidir else "00")+mode[5:]+("00000" if bidir else "")+f"{idx:03b}"+("0" if bidir else "")+f"00000{idx%4:02b}110"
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
                stream+=unit(13-j if bidir else 12,prefix+head+body)
        name="mixfield-"+("b" if bidir else "p")
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",17 if bidir else 8)
        example("seek",name+".wmv")
    # Test separately signaled forward/backward differences and half-
    # versus quarter-pixel prediction with a non-default REFDIST.
    for case,direction in enumerate(("1","00","0110","0111")*2):
        stream=unit(15,"1101001011010100"+f"{79:012b}{59:012b}"+"11001000")+unit(14,"0101000000011000")
        for i in range(9):
            order=str(i%2)+"010"
            stream+=unit(13,"11000"+order+["00","01","10","110"][i%4]+field_body(i))+unit(12,field_body(i+1))
            if i:
                for j in range(2):
                    idx=(i+j)%8
                    prefix="11100"+order+"000" if j==0 else ""
                    head=("10011" if i<5 else "01001")+"100000"+f"000{idx:03b}000110"
                    dx=["1100","011","0100","000","0101","1101","001","11"][idx]
                    if case>=4:
                        dx=["1111","1111","1011","011","1101","1001","0100","010"][idx]
                    body=""
                    for mb in range(40):
                        sign=(mb//5+i)%2
                        body+="001"+direction+dx+str(sign)
                        if case%4==3:
                            body+=dx+str(1-sign)
                    stream+=unit(13-j,prefix+head+body)
        name=f"bmove-{case}"
        (root/(name+".vc1")).write_bytes(stream)
        ff("-r","25","-f","vc1","-i",name+".vc1","-c","copy","-packet_size","512",name+".wmv")
        compare_video(name+".wmv",17)
        example("seek",name+".wmv")
    # Cross multiple ASF packets per intra picture, including a partial
    # bottom macroblock row. Exercise independent sound and image seeks.
    for version in (1,2):
        name=f"intra{version}.wmv"
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25:d=0.32",
           "-c:v",f"wmv{version}","-q:v","3","-g","1","-packet_size","512",name)
        compare_video(name,8,True)
        example("seek",name)
        # Three distinct references separated by unchanged P pictures.
        repeated=f"repeat{version}.wmv"
        ff("-f","lavfi","-i","nullsrc=s=160x120:r=25:d=0.40,geq=lum=64+64*floor(N/4):cb=128:cr=128",
           "-c:v",f"wmv{version}","-q:v","3","-g","4",repeated)
        compare_video(repeated,10,True)
        example("seek",repeated)
        # Diagonal motion reaches into the cropped bottom of the last
        # macroblock row. Cross an I picture and seek back through its GOP.
        for quality in (3,15,24):
            motion=f"motion{version}-{quality}.wmv"
            ff("-f","lavfi","-i","testsrc2=s=256x192:r=25:d=0.52,crop=160:120:2*n:4*n",
               "-c:v",f"wmv{version}","-q:v",str(quality),"-g","8","-packet_size","512",motion)
            compare_video(motion,13,True)
            example("seek",motion)
    ff("-i","intra1.wmv","-i","audio-v2-44100-2.wma","-c","copy",
       "-packet_size","512","mixed.wmv")
    assert example("rgb","mixed.wmv")==example("rgb","intra1.wmv")
    # The two startup blocks place the first decoded WMA sample 93 ms
    # after the first packet in this mux. Audio-only playback starts at PCM.
    assert example("pcm","mixed.wmv")==bytes(4101*8)+example("pcm","audio-v2-44100-2.wma")
    example("seek","mixed.wmv")
    # Delayed audio spans a full 32768-sample window. Delayed video
    # holds one black picture until the first timestamp.
    ff("-i","intra1.wmv","-itsoffset","0.8","-i","audio-v2-44100-2.wma",
       "-c","copy","late-audio.wmv")
    ff("-itsoffset","0.2","-i","intra1.wmv","-i","audio-v2-44100-2.wma",
       "-c","copy","late-video.wmv")
    assert example("pcm","late-audio.wmv")==bytes(35280*8)+example("pcm","mixed.wmv")
    assert example("rgb","late-video.wmv")==bytes(160*120*3)+example("rgb","mixed.wmv")
    example("seek","late-audio.wmv","late-video.wmv")
    # Two 48 kHz tones (440 Hz core, 960 Hz extension) sharing one 32 ms
    # interval. The custom map starts after chanmape at bit 52 of stream 1.
    raw=base64.decodebytes((Path(__file__).parent/"fixtures"/"dependent.eac3.b64").read_bytes())
    core,dep=raw[:768],raw[768:]
    def mapped(mask,stream=0):
        bits=int.from_bytes(dep,"big")
        shift=len(dep)*8-68
        bits=(bits&~(65535<<shift))|(mask<<shift)
        data=bytearray(bits.to_bytes(len(dep),"big"))
        data[2]|=stream<<3
        return checksum(data)
    from hybrid import checksum
    assert mapped(512)==dep
    # E.1.3.2.27. Repackage the stereo core with block offsets just
    # below, at and above the 512-word boundary.
    original=f"{int.from_bytes(core,'big'):0{len(core)*8}b}"
    assert original[107]=="0"
    for words in (511,512,513):
        width=4+(words-1).bit_length()
        offsets="".join(f"{pos+5*width:0{width}b}" for pos in (2378,3781,4356,4931,5506))
        bits=original[:21]+f"{words-1:011b}"+original[32:107]+"1"+offsets+original[108:-16]
        data=checksum(bytearray(int(bits.ljust(words*16,"0"),2).to_bytes(words*2,"big")))
        name=f"block-start-{words}.eac3"
        (root/name).write_bytes(data*8)
        pcm=array.array("f",example("pcm",name))
        ref=array.array("f",ff("-i",name,"-f","f32le","-"))
        assert len(pcm)==len(ref)==8*1536*2
        assert max(abs(x-y) for x,y in zip(pcm,ref))<0.002
        example("seek",name)
    print("E-AC-3 variable-width block offsets and seeking OK")
    # E.2.7. Signal a left-channel onset in a later frame. Compare to
    # a separate time-domain reconstruction using the original stereo PCM.
    onset,extension=3972,72
    bits=original[:58]+"1"+original[59:107]+"1"+f"{onset//4:010b}{extension:08b}"+"0"+original[107:]
    marked=checksum(bytearray(int(bits[:len(original)],2).to_bytes(len(core),"big")))
    name="transient.eac3"
    (root/name).write_bytes((marked+core*3)*5)
    (root/"plain.eac3").write_bytes(core*20)
    plain=array.array("f",example("pcm","plain.eac3"))
    actual=array.array("f",example("pcm",name))
    assert len(actual)==len(plain)==20*1536*2
    expected=plain[:]
    pn=256+onset%256
    for base in range(0,len(plain)//2,4*1536):
        start=base+onset-pn-extension-256
        source=base+onset-512-2*pn
        for j in range(base+onset-start):
            fade=min(j/255,(base+onset-start-j-1)/127,1)
            weight=math.sin(math.pi*fade/2)**2
            expected[2*(start+j)]=plain[2*(start+j)]*(1-weight)+plain[2*(source+j)]*weight
    assert max(abs(x-y) for x,y in zip(plain,expected))>0.01
    assert max(abs(x-y) for x,y in zip(actual,expected))<0.002
    ff("-i",name,"-c","copy",name+".mkv")
    assert example("pcm",name+".mkv")==actual.tobytes()
    example("seek",name,name+".mkv")
    print("E-AC-3 transient pre-noise correction across frames and seeks OK")
    for mask in (512,40960):
        name=f"dependent-{mask}.eac3"
        (root/name).write_bytes((core+mapped(mask))*8)
        pcm=array.array("f",example("pcm",name))
        # Surround channels are mixed 3 dB lower, without overflow.
        expected=array.array("f",ff("-i",name,*STEREO,"-f","f32le","-"))
        assert len(pcm)==len(expected)==8*1536*2
        assert math.sqrt(sum((x-y)**2 for x,y in zip(expected,pcm))/len(pcm))<0.0001
        ff("-i",name,"-c","copy",name+".mkv")
        assert example("pcm",name+".mkv")==pcm.tobytes()
        example("seek",name,name+".mkv")
    (root/"anchors.eac3").write_bytes(raw*258)
    example("seek","anchors.eac3")
    for invalid in [dep,core+dep[:-1],core+mapped(32768)]:
        (root/"bad.eac3").write_bytes(invalid)
        assert b"Unsupported or invalid" in example("check","bad.eac3")
    print("E-AC-3 dependent speaker mapping, packet grouping, malformed input and seeking OK")
    # Single mono E-AC-3 interval built from a 6600 Hz tone. SPX copies
    # bins starting at 61 into 133..229 and crosses one source wrap.
    spectral=base64.decodebytes((Path(__file__).parent/"fixtures"/"spectral.eac3.b64").read_bytes())
    for noisy in (False,True):
        name=f"spectral-{noisy}.eac3"
        data=bytearray(spectral)
        if noisy:
            # Change the five-bit blend field from 31 to zero.
            assert data[13]>>3==31
            data[13]&=7
            data=checksum(data)
        (root/name).write_bytes(data*8)
        output=example("pcm",name)
        assert output==example("pcm",name)
        a=array.array("f",output)[::2]
        ref=array.array("f",ff("-i",name,"-f","f32le","-"))
        assert len(a)==len(ref)==12288
        if noisy:
            # The independently seeded noise differs. Compare energy in
            # the full signal and after two first differences.
            for order in range(3):
                ratio=sum(x*x for x in a)/sum(x*x for x in ref)
                assert 0.8<ratio<1.2,(order,ratio)
                a=[x-y for x,y in zip(a,a[1:])]
                ref=[x-y for x,y in zip(ref,ref[1:])]
        else:
            assert math.sqrt(sum((x-y)**2 for x,y in zip(a,ref))/len(a))<0.0001
        example("seek",name)
    print("E-AC-3 spectral extension, attenuation, noise energy and seeking OK")
    # Recode the coupling parameters of one 15.1 kHz stereo frame
    # without changing the exponents, allocation or quantized audio.
    core=base64.decodebytes((Path(__file__).parent/"fixtures"/"coupling.eac3.b64").read_bytes())
    (root/"conventional.eac3").write_bytes(core*8)
    reference=array.array("f",ff("-i","conventional.eac3","-f","f32le","-"))
    bits="".join(f"{x:08b}" for x in core)
    # Coordinate reuse and reserved fields in blocks 1 through 5.
    for offset in (5567,5031,4495,3959,2595):
        assert bits[offset:offset+2]=="00"
        bits=bits[:offset]+"00000"+bits[offset+2:]
    for gain,ratio in [(4,1),(8,0.5),(31,0)]:
        # Table E.2.8, sub-bands 12 through 18. Custom band edges
        # at bins 133, 145, 181 and 217 match the conventional frame.
        header="1"+"1010"+"1100"+"1"+"011011"+"0"
        params="00100"*3+f"{gain:05b}"*3+"0"*19
        encoded=bits[:110]+header+params+bits[173:-18]
        encoded=encoded[:21]+f"{385:011b}"+encoded[32:]
        packet=checksum(bytearray(int(encoded.ljust(772*8,"0"),2).to_bytes(772,"big")))
        name=f"ecpl-{gain}.eac3"
        (root/name).write_bytes(packet*8)
        samples=array.array("f",example("pcm",name))
        assert len(samples)==len(reference)==24576
        for channel in (0,1):
            actual=samples[channel::2]
            expected=reference[channel::2]
            if channel==0 or gain==4:
                assert math.sqrt(sum((a-b)**2 for a,b in zip(actual,expected))/len(actual))<0.0001
            measured=math.sqrt(sum(a*a for a in actual)/sum(a*a for a in expected))
            assert abs(measured-(ratio if channel else 1))<0.02
        example("seek",name)
    print("Enhanced coupling, gain ratios and coordinate reuse OK")
    from hybrid import packet as hybrid_packet
    for snr,pointers in [(8,(6,3,1)),(9,(8,5,3)),(10,(8,7,5)),(15,(11,10,10)),(35,(19,19,19))]:
        for mode in range(4 if snr==15 else 1):
            name=f"hybrid-{snr}-{mode}.eac3"
            (root/name).write_bytes(hybrid_packet(snr,mode,pointers)*4)
            ref=array.array("f",ff("-f","eac3","-i",name,"-f","f32le","-"))
            pcm=array.array("f",example("pcm",name))[::2]
            assert len(pcm)==len(ref)==6144
            error=math.sqrt(sum((a-b)**2 for a,b in zip(pcm,ref))/len(ref))
            assert error<0.00002,(name,error)
            example("seek",name)
    print("E-AC-3 adaptive hybrid transform, vector and all gain modes OK")
    for codec in ("ac3","eac3"):
        for hz in (32000,44100,48000):
            name=f"pair-{hz}.{codec}"
            ff("-f","lavfi","-i",f"aevalsrc=0.5*sin(440*2*PI*t)|0.3*sin(660*2*PI*t):s={hz}:d=0.6","-c:a",codec,"-b:a","192k",name)
            compare_audio(name)
            example("seek",name)
        for fmt in ("matroska","mpegts"):
            mux=codec+"."+fmt
            ff("-f","lavfi","-i","testsrc2=s=160x120:d=0.6","-i",name,"-c:v","libx264","-bf","0","-c:a","copy","-f",fmt,mux)
            example("seek",mux)
        surround="six."+codec
        ff("-f","lavfi","-i","aevalsrc=sin(440*2*PI*t)*0.4:s=48000:d=0.6","-ac","6","-b:a","448k","-c:a",codec,surround)
        example("seek",surround)
    ff("-f","lavfi","-i","testsrc2=s=160x120:d=0.6","-i","pair-48000.ac3","-c:v","mpeg2video","-c:a","copy","-f","vob","audio.vob")
    example("seek","audio.vob")
    from dvd_fixture import make_disc
    make_disc(root)
    example("seek","VIDEO_TS.IFO")
    from dvd_fixture import make_angles
    angles=root/"angles"
    angles.mkdir()
    (angles/"audio.vob").write_bytes((root/"audio.vob").read_bytes())
    ff("-f","lavfi","-i","testsrc2=s=160x120:d=0.6","-i","pair-48000.ac3","-vf","hflip",
       "-c:v","mpeg2video","-c:a","copy","-f","vob","angles/second.vob")
    make_angles(angles)
    example("seek","angles/VIDEO_TS.IFO","angles/VTS_01_0.IFO/Title 01 Angle 2.dvd")
    from dvd_fixture import interleave
    for filename,transform in [("audio.vob","null"),("second.vob","hflip")]:
        ff("-y","-f","lavfi","-i","testsrc2=s=160x120:d=2.4","-f","lavfi","-i","sine=sample_rate=48000:d=2.4",
           "-c:v","mpeg2video","-g","5","-vf",transform,"-c:a","ac3","-f","dvd","angles/"+filename)
    interleave(angles)
    example("seek","angles/VIDEO_TS.IFO","angles/VTS_01_0.IFO/Title 01 Angle 2.dvd")
    # Dither is intentionally independent of the reference decoder.
    ff("-f","lavfi","-i","anoisesrc=seed=33:r=48000:d=0.35:a=0.45","-ac","1","-c:a","ac3","-b:a","96k","dither.ac3")
    a=array.array("f",example("pcm","dither.ac3"))[::2]
    ref=array.array("f",ff("-i","dither.ac3","-f","f32le","-"))
    assert len(a)==len(ref)
    assert abs(sum(x*x for x in a)/sum(x*x for x in ref)-1)<0.02
    assert sum(x*y for x,y in zip(a,ref))/sum(x*x for x in ref)>0.90
    for hz in (8000,16000,32000,44100,48000):
        for nc in (1,2):
            name=f"noise-{hz}-{nc}.ogg"
            ff("-f","lavfi","-i",f"anoisesrc=seed=33:r={hz}:d=2.6:a=0.45","-ac",str(nc),"-c:a","libvorbis",name)
            actual=array.array("f",example("pcm",name))
            expected=array.array("f",ff("-i",name,"-f","f32le","-"))
            assert len(actual)==round(hz*2.6)*2 and len(expected)==round(hz*2.6)*nc
            for channel in range(2):
                a=actual[channel::2]
                ref=expected[channel%nc::nc]
                assert max(abs(x-y) for x,y in zip(a,ref))<0.00001
            example("seek",name)
    ff("-i",name,"-c","copy","audio.webm")
    assert example("pcm","audio.webm").startswith(example("pcm",name))
    example("seek","audio.webm")
    print("Vorbis mono/stereo, five rates, Ogg and WebM seek OK")
    # Short speech-mode vectors exercise all SILK bandwidths and frame lengths.
    for hz, bitrate, ms in [(8000,9000,10),(12000,11000,40),(16000,16000,60),(16000,16000,20)]:
        name=f"speech-{hz}-{ms}.opus"
        ff("-f","lavfi","-i",f"anoisesrc=seed=52:a=0.2:d=1.117:r={hz}",
           "-c:a","libopus","-application","voip","-frame_duration",str(ms),"-b:a",str(bitrate),name)
        reference=array.array("f",ff("-i",name,"-f","f32le","-"))
        actual=array.array("f",example("pcm",name))
        assert len(actual)==len(reference)*2 and actual[::2]==actual[1::2]
        assert sum((x-y)**2 for x,y in zip(actual[::2],reference)) < 0.03*sum(x*x for x in reference)
        ff("-i",name,"-c","copy",name+".webm")
        assert example("pcm",name+".webm")==actual.tobytes()
        example("seek",name,name+".webm")
    ff("-f","lavfi","-i","aevalsrc=0.1*sin(2*PI*(329+20*t)*t)|0.1*sin(2*PI*(437+27*t)*t):d=1.117:s=16000",
       "-c:a","libopus","-application","voip","-b:a","20000","pair.opus")
    reference=array.array("f",ff("-i","pair.opus","-f","f32le","-"))
    actual=array.array("f",example("pcm","pair.opus"))
    assert len(actual)==len(reference)
    for c in (0,1):
        a,b=actual[c::2],reference[c::2]
        assert sum((x-y)**2 for x,y in zip(a,b)) < 0.1*sum(x*x for x in b)
    example("seek","pair.opus")
    print("Opus SILK speech, stereo, Ogg and WebM seek OK")
    # CELT-only packets, including independent left and right channels.
    for ms,br,channels in [(2.5,64,1),(5,96,1),(10,48,1),(20,64,1),(20,128,2)]:
        source="anoisesrc=seed=9:d=0.72:r=48000:a=0.2"
        if channels==2:
            source="aevalsrc=0.1*sin(2*PI*312*t)|0.1*sin(2*PI*420*t):s=48000:d=0.72"
        name=f"celt-{ms}-{channels}.opus"
        ff("-f","lavfi","-i",source,"-c:a","libopus","-application","lowdelay",
           "-b:a",f"{br}k","-frame_duration",str(ms),name)
        a=array.array("f",example("pcm",name))
        b=array.array("f",ff("-i",name,"-f","f32le","-"))
        assert len(a)==69120 and len(b)==34560*channels
        for c in range(2):
            x,y=a[c::2],b[c%channels::channels]
            assert sum((i-j)**2 for i,j in zip(x,y))<0.04*sum(j*j for j in y),name
        ff("-i",name,"-c","copy",name+".webm")
        assert example("pcm",name+".webm")==a.tobytes()
        example("seek",name,name+".webm")
    print("Opus CELT waveform, container trim and seeking OK")
    # Full-band speech and mode changes under the voice encoder.
    for ms,br,channels in [(10,24,1),(20,18,1),(20,32,2)]:
        source="anoisesrc=seed=10:d=0.9:r=48000:a=0.25"
        if channels==2:
            source="aevalsrc=0.1*sin(2*PI*329*t)|0.1*sin(2*PI*437*t):s=48000:d=0.9"
        name=f"hybrid-{ms}-{br}.opus"
        ff("-f","lavfi","-i",source,"-c:a","libopus","-application","voip",
           "-b:a",f"{br}k","-frame_duration",str(ms),name)
        a=array.array("f",example("pcm",name))
        b=array.array("f",ff("-i",name,"-f","f32le","-"))
        assert len(a)==86400 and len(b)==43200*channels
        for c in range(2):
            x,y=a[c::2],b[c%channels::channels]
            assert sum((i-j)**2 for i,j in zip(x,y))<0.05*sum(j*j for j in y),name
        example("seek",name)
    print("Opus hybrid waveform and seeking OK")
    # Compare the family 1 stereo mix, with the center and surrounds
    # 3 dB lower and all weights scaled so that they cannot overflow.
    for layout,ch in [("3.0",3),("quad",4),("5.0",5),("5.1",6),("6.1",7),("7.1",8)]:
        tones="|".join(f"0.08*sin(2*PI*{hz}*t)" for hz in [320,410,510,90,620,750,830,940][:ch])
        name=f"surround-{layout}.opus"
        ff("-f","lavfi","-i",f"aevalsrc={tones}:c={layout}:s=48000:d=0.38",
           "-c:a","libopus","-mapping_family","1","-b:a",f"{64*ch}k",name)
        a=array.array("f",example("pcm",name))
        b=array.array("f",ff("-i",name,*STEREO,"-f","f32le","-"))
        assert len(a)==len(b)==36480
        for c in range(2):
            y=b[c::2]
            error=sum((i-j)**2 for i,j in zip(a[c::2],y))/sum(j*j for j in y)
            assert error<0.01,(name,c,error)
        ff("-i",name,"-c","copy",name+".webm")
        assert example("pcm",name+".webm")==a.tobytes()
        example("seek",name,name+".webm")
    print("Opus multistream channel mapping and seek OK")
    for hz,br in [(48000,192),(44100,224),(44100,96),(32000,96),(22050,96),(24000,128),(16000,64)]:
        name=f"{hz}-{br}.mp2"
        ff("-f","lavfi","-i",f"aevalsrc=0.45*sin(440*2*PI*t)|0.35*sin(1380*2*PI*t):s={hz}:d=0.6","-c:a","mp2","-b:a",f"{br}k",name)
        compare_audio(name)
        example("seek",name)
    for codec, name, flags in [
        ("mpeg1video","test.m1v",[]),
        ("mpeg2video","test.m2v",[]),
        ("mpeg2video","alternate.m2v",["-intra_vlc","1","-alternate_scan","1","-non_linear_quant","1","-qmax","28"]),
        ("mpeg2video","broadcast.ts",[])]:
        ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","24","-c:v",codec,
           "-bf","2","-q:v","3",*flags,name)
        compare_video(name,24,True)
        example("seek",name)
    for name,source,fmt in [("film.mpg","test.m1v","mpeg"),("disc.vob","test.m2v","vob")]:
        ff("-i",source,"-i","48000-192.mp2","-c","copy","-f",fmt,name)
        example("seek",name)
        assert example("rgb",name)==example("rgb",source)
        def start_time(track):
            return float(sp.check_output(["ffprobe","-loglevel","error","-select_streams",track,
                "-show_entries","stream=start_time","-of","default=nw=1:nk=1",name],cwd=root))
        shift=round(48000*(start_time("a:0")-start_time("v:0")))
        # The first picture of the second file has no time stamp. FFmpeg
        # reports the next one, which is shown 40 ms later.
        shift+=1920*(fmt=="vob")
        pcm=example("pcm","48000-192.mp2")
        assert example("pcm",name)==bytes(8*max(0,shift))+pcm[8*max(0,-shift):]
    ff("-f","lavfi","-i","color=red:size=64x48","-frames:v","1","-threads:v","1","cover.jpg")
    cover=example("rgb","cover.jpg")
    assert len(cover)==64*48*3 and min(cover[0::3])>230 and max(cover[1::3])<25
    for image,options in [
        ("plain.png",["-pix_fmt","rgb24"]),("adam.png",["-pix_fmt","rgb24","-pred","mixed","-flags","+ilme"]),
        ("gray.png",["-pix_fmt","gray"]),("indexed.png",["-pix_fmt","pal8"]),
        ("bottom.bmp",["-pix_fmt","bgr24"]),("palette.bmp",["-pix_fmt","pal8"]),
        ("motion.gif",["-pix_fmt","rgb8"])]:
        ff("-f","lavfi","-i","testsrc2=s=170x110:r=10:d=1","-frames:v",
           "10" if image.endswith("gif") else "1","-threads:v","1",*options,image)
        expected=ff("-i",image,"-vsync","0","-pix_fmt","rgb24","-f","rawvideo","-")
        actual=example("rgb",image)
        assert actual==expected,(image,len(actual),len(expected))
        print(image,"exact RGB")
    ff("-f", "lavfi", "-i", "aevalsrc=0.6*sin(300*t)|0.4*cos(533*t):s=44100:d=0.55", "signal.wav")
    ff("-f", "lavfi", "-i", "testsrc2=s=160x120:d=0.5", "video.y4m")
    for ext in ["flac", "au"]:
        ff("-i", "signal.wav", "signal." + ext)
    for rate in ["32000", "44100", "48000"]:
        ff("-i", "signal.wav", "-ar", rate, "-b:a", "128k", rate+".mp3")
        compare_audio(rate+".mp3")
    ff("-i", "signal.wav", "-aac_pns", "0", "lc.aac")
    compare_audio("lc.aac")
    ff("-i", "signal.wav", "noise.aac")
    avc = ["-c:v", "libx264", "-profile:v", "baseline", "-preset", "ultrafast", "-threads:v", "1"]
    ff("-i", "video.y4m", *avc, "-x264-params", "keyint=1:deblock=0,0", "intra.h264")
    ff("-i", "video.y4m", "-i", "signal.wav", *avc, "-c:a", "aac", "-aac_pns", "0", "movie.mp4")
    ff("-i", "movie.mp4", "-c", "copy", "movie.mkv")
    ff("-i", "video.y4m", "-c:v", "libx264", "-profile:v", "baseline", "-threads:v", "1", "multi.h264")
    ff("-stream_loop", "14", "-i", "signal.wav", "-q:a", "3", "long.mp3")
    src = (root / "movie.mp4").read_bytes()
    assert src.index(b"moov") > src.index(b"mdat")
    shift = 1 << 32
    with (root / "sparse.mp4").open("wb") as f:
        f.write(b"\0\0\0\1free"+shift.to_bytes(8, "big"))
        f.seek(shift)
        f.write(relocate(src, shift))
    assert (root / "sparse.mp4").stat().st_size > shift
    (root / "test.srt").write_text("1\n00:00:00,000 --> 00:00:00,400\nBear test\n")
    for ext, sub in [("mp4", "mov_text"), ("mkv", "srt")]:
        ff("-i", "movie.mp4", "-i", "signal.wav", "-i", "test.srt",
           "-map", "0:v", "-map", "0:a", "-map", "1:a", "-map", "2:s",
           "-c:v", "copy", "-c:a", "aac", "-filter:a:1", "volume=0.1",
           "-c:s", sub, "tracks."+ext)
    example("tracks", "tracks.mp4", "tracks.mkv")
    font=Path("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
    if font.exists():
        ff("-i","movie.mp4","-i","test.srt","-map","0","-map","1","-c","copy","-c:s","ass",
           "-metadata:s:s:0","language=fra","-attach",str(font),"-metadata:s:t:0","mimetype=application/x-truetype-font","styles.mkv")
        example("tracks","styles.mkv")
    (root/"chapters.txt").write_text(";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=240\ntitle=First\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=240\nEND=520\ntitle=Second\n")
    for ext in ("mp4","mkv"):
        ff("-i","movie.mp4","-i","chapters.txt","-map_chapters","1","-c","copy","chapters."+ext)
    example("chapters","chapters.mp4","chapters.mkv")
    # Repeat the UI transport and track-switch test with all tracks above 4 GiB.
    with (root / "large-tracks.mp4").open("wb") as f:
        f.write(b"\0\0\0\1free"+shift.to_bytes(8, "big"))
        f.seek(shift)
        f.write(relocate((root / "tracks.mp4").read_bytes(), shift))
    sp.run(["cargo", "test", "--locked", "--bin", "bear-player", "transport"],
           env=dict(os.environ, SDL_AUDIODRIVER="dummy", SDL_VIDEODRIVER="dummy",
                    BEAR_TEST_MOVIE=str(root / "large-tracks.mp4")), check=True)
    ff("-i","movie.mp4","-c","copy","-f","mpegts","movie.ts")
    compare_video("movie.ts")
    example("seek","movie.ts")
    ts=(root/"movie.ts").read_bytes()
    (root/"movie.m2ts").write_bytes(b"".join(bytes(4)+ts[i:i+188] for i in range(0,len(ts),188)))
    example("seek","movie.m2ts")
    assert example("rgb","movie.m2ts")==example("rgb","movie.ts")
    ff("-i","movie.ts","-map","0:a","-c","copy","-f","adts","transport.aac")
    audio=example("pcm","transport.aac")
    samples=example("pcm","movie.ts")
    assert len(samples)>8000 and samples==audio[-len(samples):]
    compare_audio("movie.mp4")
    for path in ["intra.h264", "multi.h264", "movie.mp4", "movie.mkv"]:
        compare_video(path)
    print(example("seek", "signal.wav", "signal.au", "signal.flac", "video.y4m",
                  "32000.mp3", "44100.mp3", "48000.mp3", "lc.aac", "noise.aac",
                  "movie.mp4", "movie.mkv", "long.mp3", "multi.h264", "sparse.mp4").decode())
    cache=root/"index"
    os.environ["BEAR_TEST_CACHE"]=str(cache)
    for attempt in range(3):
        example("seek","long.mp3","lc.aac","signal.flac")
        entries=list(cache.glob("*.idx"))
        assert len(entries)>=2 and all(f.stat().st_size>=16 for f in entries)
        if attempt==1:
            for f in entries:
                f.write_bytes(b"damaged")
    del os.environ["BEAR_TEST_CACHE"]
    lower = []
    for rate in ["8000","11025","12000","16000","22050","24000"]:
        name=rate+".mp3"
        ff("-i","signal.wav","-ar",rate,"-b:a","32k",name)
        compare_audio(name)
        lower.append(name)
    print(example("seek",*lower).decode())

    # All AVC fixtures are generated from raw video, then decoded independently.
    high = ["-c:v","libx264","-profile:v","high","-threads:v","1"]
    ff("-i","video.y4m",*high,"high.h264")
    ff("-i","video.y4m","-i","signal.wav",*high,"-c:a","aac","high.mp4")
    ff("-i","high.mp4","-c","copy","high.mkv")
    ff("-i","video.y4m","-c:v","libx264","-profile:v","main","-threads:v","1",
       "-x264-params","bframes=2:ref=1:b-pyramid=none:weightp=0:weightb=0","main.h264")
    ff("-f","lavfi","-i","testsrc2=s=160x120:d=2",*high,"-g","25","gops.mp4")
    frames=json.loads(sp.check_output(["ffprobe","-v","error","-select_streams","v:0",
        "-show_entries","frame=pkt_size,pict_type","-of","json","gops.mp4"],cwd=root))["frames"]
    order=[*range(len(frames)),3,30,19,0]
    records=sp.check_output([Path("target/release/examples")/("inspect.exe" if os.name=="nt" else "inspect"),root/"gops.mp4",*map(str,order)],text=True).splitlines()
    assert len(records)==len(order)
    movement=0
    for expected,record in zip(order,records):
        i,kind,size,moving=record.split()
        assert int(i)==expected and int(size)==int(frames[expected]["pkt_size"])
        assert ("I" if kind=="IDR" else kind)==frames[expected]["pict_type"]
        movement+=int(moving)
    assert movement>0
    print("AVC inspector frame type and size matched ffprobe after seeks")
    ff("-i","video.y4m",*high,"-x264-params","cabac=0:ref=1:bframes=0","high-cavlc.h264")
    ff("-i","gops.mp4","-f","lavfi","-i","sine=frequency=440:duration=2:sample_rate=48000",
       "-c:v","copy","-c:a","aac","-aac_pns","0","clean.mp4")
    for stream,packet,name in [("v",7,"broken-video.mp4"),("a",30,"broken-audio.mp4")]:
        import json
        info=json.loads(sp.check_output(["ffprobe","-v","error","-select_streams",stream,
             "-show_entries","packet=pos,size","-of","json","clean.mp4"],cwd=root))
        p=info["packets"][packet]
        start,size=int(p["pos"]),int(p["size"])
        data=bytearray((root/"clean.mp4").read_bytes())
        data[start:start+size]=b"\xff"*size
        (root/name).write_bytes(data)
        assert sp.run([Path("target/release/examples/benchmark").resolve(),root/name],
                      capture_output=True).returncode!=0
    example("recovery","clean.mp4","broken-video.mp4","broken-audio.mp4")
    ff("-i","high.mp4","-c","copy","-movflags","+empty_moov+frag_keyframe+default_base_moof","fragments.mp4")
    compare_video("fragments.mp4")
    example("seek","fragments.mp4")
    videos=["high-cavlc.h264","main.h264","high.h264","high.mp4","high.mkv","gops.mp4"]
    # Preserve a deliberate 40/80 ms cadence across B-picture reordering.
    ff("-i","video.y4m","-vf","setpts=N+floor(N/2)","-fps_mode","vfr",
       *high,"-use_editlist","0","vfr.mp4")
    ff("-i","vfr.mp4","-c","copy","vfr.mkv")
    videos.extend(["vfr.mp4","vfr.mkv"])
    # Check frame order and sample precision across both access paths.
    for name, params in [
        ("temporal.h264", "direct=temporal"),
        ("partial.h264", "slice-max-mbs=13"),
        ("partial-cavlc.h264", "slice-max-mbs=7:cabac=0"),
        ("rows.h264", "slices=3"),
        ("rows-cavlc.h264", "slices=3:cabac=0"),
        ("combined.mp4", "slices=3:direct=temporal"),
        ("top.h264", "tff=1"),
        ("bottom.h264", "bff=1"),
    ]:
        ff("-i", "video.y4m", *high, "-x264-params", params, name)
        videos.append(name)
    ff("-i", "video.y4m", "-pix_fmt", "yuv420p10le", "-c:v", "libx264",
       "-threads:v", "1", "ten.h264")
    # Alternating line polarity makes the encoder use field-coded MB pairs.
    field = r"testsrc2=s=160x120:r=25:d=0.52,geq=lum=if(mod(Y\,2)\,255-lum(X\,Y)\,lum(X\,Y)):cb=128:cr=128"
    ff("-f", "lavfi", "-i", field, *high, "-x264-params", "tff=1:keyint=1", "fields.h264")
    ff("-f", "lavfi", "-i", "testsrc2=s=160x120:r=50:d=0.52,tinterlace=mode=interleave_top",
       *high, "-x264-params", "tff=1:keyint=1", "mixed.h264")
    ff("-f", "lavfi", "-i", field, *high, "-x264-params",
       "tff=1:ref=1:bframes=0:weightp=0", "field-motion.h264")
    mixed = "testsrc2=s=160x120:r=50:d=0.52,tinterlace=mode=interleave_top"
    simple = "tff=1:ref=1:bframes=2:b-pyramid=none:weightp=0:weightb=0:"
    for name, source, params in [
        ("mixed-p.h264", mixed, "tff=1:ref=1:bframes=0:weightp=0"),
        ("mixed-spatial.h264", mixed, simple + "direct=spatial"),
        ("mixed-temporal.h264", mixed, simple + "direct=temporal"),
        ("mixed-weighted.h264", mixed, "tff=1"),
        ("mixed-bottom.h264", mixed, "bff=1:direct=temporal"),
        ("mixed-slices.h264", mixed, "tff=1:slices=2"),
        ("mixed-cavlc.h264", mixed, "tff=1:cabac=0:slices=2"),
        ("field-spatial.h264", field, simple + "direct=spatial"),
        ("field-temporal.h264", field, simple + "direct=temporal"),
        ("field-cavlc.h264", field, "tff=1:cabac=0:slices=2"),
    ]:
        ff("-f", "lavfi", "-i", source, *high, "-x264-params", params, name)
        videos.append(name)
    # The left field pair's odd corner first affects prediction after
    # the shorter clips end. Check propagation through subsequent P pictures.
    ff("-f", "lavfi", "-i", mixed.replace("d=0.52", "d=1.6"), *high,
       "-x264-params", "tff=1:ref=1:bframes=0:weightp=0", "long-mixed.h264")
    compare_video("long-mixed.h264", 40)
    print(example("seek", "long-mixed.h264").decode())
    for bottom in (0, 1):
        for temporal in (0, 1):
            name = f"pairs-{bottom}-{temporal}.h264"
            (root / name).write_bytes(field_pairs(bottom, temporal))
            compare_video(name, 5)
            print(example("seek", name).decode())
    for bottom in range(2):
        for large in range(2):
            name = f"residual-{bottom}-{large}.h264"
            (root / name).write_bytes(residual_pairs(bottom, large))
            compare_video(name, 3)
            print(example("seek", name).decode())
        for start in range(2):
            for temporal in range(2):
                name = f"transition-{start}-{bottom}-{temporal}.h264"
                (root / name).write_bytes(transitions(start, bottom, temporal))
                compare_video(name, 6)
                print(example("seek", name).decode())
    (root / "cabac-pairs.h264").write_bytes(cabac_pairs())
    compare_video("cabac-pairs.h264", 3)
    print(example("seek", "cabac-pairs.h264").decode())
    (root / "twelve.h264").write_bytes(high12())
    compare_video("twelve.h264",2)
    print(example("seek","twelve.h264").decode())
    videos.extend(["field-motion.h264","ten.h264", "fields.h264", "mixed.h264"])
    for path in videos:
        compare_video(path,50 if path=="gops.mp4" else 13)
    print(example("seek",*videos).decode())

    # FDK-AAC synthetic fixtures exercise both implicit and sync-extension SBR.
    he=["he.aac","hf.aac","he.m4a","ps.aac","ps.m4a","wide.aac"]
    for name in he:
        encoded=Path(__file__).parent / "fixtures" / (name+".b64")
        (root/name).write_bytes(base64.decodebytes(encoded.read_bytes()))
        actual=array.array("f",example("pcm",name))
        reference=array.array("f",ff("-i",name,"-f","f32le","-"))
        if name.endswith(".m4a"):
            # iTunSMPB counts samples of the core, 22050 a second. FFmpeg
            # takes them for output samples and keeps the padding.
            delay,length=(0x800,0x2f60) if name=="he.m4a" else (0xc00,0x44e8)
            assert len(actual)==4*length
            reference=reference[2*delay:][:len(actual)]
        assert len(actual)==len(reference)
        rate=int(example("check",name).split()[-5])
        assert rate==(48000 if name=="hf.aac" else 44100)
        rms=math.sqrt(sum((x-y)**2 for x,y in zip(actual,reference))/len(actual))
        print(name,rate,"Hz, RMS error",rms)
        assert rms < (0.004 if name=="hf.aac" else 0.001)
        if name.startswith(("ps.", "wide.")):
            # A dual-mono fallback must never pass this test.
            assert max(abs(l-r) for l, r in zip(actual[::2], actual[1::2])) > 0.2
        if name=="hf.aac":
            # The two narrow peaks are above the 12 kHz core Nyquist limit.
            for channel,hz in enumerate([15187.5,14062.5]):
                def amplitude(samples):
                    data=samples[16384+channel:32768:2]
                    return 2*abs(sum(x*complex(math.cos(t),math.sin(t)) for i,x in enumerate(data)
                                     for t in [2*math.pi*i*hz/rate]))/len(data)
                assert amplitude(actual)>0.075
                assert abs(amplitude(actual)-amplitude(reference))<0.01
    print(example("seek",*he).decode())

    # Measure decoder ownership independently of the desktop renderer and OS caches.
    import sync
    (root/"timing").mkdir()
    sync.check(root/"timing")
    print(example("lifetime","movie.mp4","video.y4m","signal.wav","signal.flac",
          "44100.mp3","lc.aac","sample.ivf","vp9.webm","inter.mp4","inter.hevc",
          "noise-48000-2.ogg","pair-48000.ac3","pair-48000.eac3","48000-192.mp2",
          "test.m2v","audio.vob","broadcast.ts","slices.hevc","tiles.hevc").decode())
