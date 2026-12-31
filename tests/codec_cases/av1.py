"""AV1 intra modes, motion, reference reuse and restoration."""
import array
import base64
import random
from pathlib import Path


def vector(name):
    """Read the original libaom packet data without re-encoding it."""
    return (Path(__file__).parent / "vectors" / (name + ".ivf")).read_bytes()


def encoded_vector(name):
    """Return the encoded fixture expected by the inline test tables."""
    return base64.b64encode(vector(name))


def lossless(rig):
    # Use fixed libaom keyframes so changes in encoder partition
    # choices cannot silently change the modes under test. Lossless 4:2:0,
    # -cpu-used 6 -g 1 -crf 0. Flat fields and a three-level palette.
    for name,w,h,frames,encoded in [
        ("av1-0.ivf",256,192,4,
         "REtJRgAAIABBVjAxAAHAABkAAAABAAAABAAAAAAAAAAuAAAAAAAAAAAAAAASAAoL"
         "AAAAA7/9+bXyAIAyHRAAgAAAAEsXytby1Mhk4tpr6tU+uSSIPTeyChOALgAAAAEA"
         "AAAAAAAAEgAKCwAAAAO//fm18gCAMh0QAIAAAABLF9wXO1MhlRVW+rVNRxzyswly"
         "3CpvkC4AAAACAAAAAAAAABIACgsAAAADv/35tfIAgDIdEACAAAAASxfr2q1rxr3q"
         "y+4ebRog/Nmly/3hYfAtAAAAAwAAAAAAAAASAAoLAAAAA7/9+bXyAIAyHBAAgAAA"
         "AEr4CcbFW6j5rfVqmoMxD9ox1huRW+Q="
        ),
        ("av1-1.ivf",64,64,1,
         encoded_vector("av1-1")
        ),
    ]:
        (rig.root/name).write_bytes(base64.b64decode(encoded))
        raw=rig.ff("-i",name,"-pix_fmt","yuv420p","-f","rawvideo","-")
        size=w*h
        assert len(raw)==size*3//2*frames
        expected=bytearray()
        for start in range(0,len(raw),size*3//2):
            for i in range(size):
                j=start+size+(i//w//2)*(w//2)+i%w//2
                y=298*(raw[start+i]-16)+128
                u,v=raw[j]-128,raw[j+size//4]-128
                expected.extend(
                    max(0, min(255, x >> 8))
                    for x in (y + 409 * v, y - 100 * u - 208 * v, y + 516 * u)
                )
        assert rig.example("rgb",name)==expected,name
        rig.example("seek",name)
        print(name,frames,"lossless AV1 frames matched and seek OK")


def edges(rig):
    # Exercise frame-edge partitions, chroma-from-luma, palette caching
    # and directional prediction. Keep the comparison independent of
    # the encoder's decisions by using uncompressed source samples.
    for w, h, noise in [
        (160, 120, False),
        (320, 240, True),
        (640, 360, True),
        (159, 117, True),
        (17, 31, True),
        (384, 64, True),
    ]:
        size=w*h
        stride=(w+1)//2
        uv=stride*((h+1)//2)
        raw=(random.Random(201 if w==320 else 205).randbytes(size+uv*2)
             if noise else rig.ff("-f","lavfi","-i",
                "testsrc2=size=160x120:rate=4",
                              "-frames:v","4","-f","rawvideo","-"))
        options=["-cpu-used","6","-tiles","1x1"]
        if w==384:
            # Six repeated 64-pixel strips. The last strip can copy the
            # first across the four-column intra block copy delay.
            rng=random.Random(1022)
            raw = b"".join(
                rng.randbytes(n) * 6 for n in (64, 32, 32) for _ in range(n)
            )
            options=["-cpu-used","2","-enable-intrabc","1",
                     "-aom-params","tune-content=screen:sb-size=64"]
        name=f"av1-{w}x{h}.ivf"
        (rig.root/"input.yuv").write_bytes(raw)
        rig.ff("-f","rawvideo","-pix_fmt",
           "yuv420p","-s",f"{w}x{h}","-i","input.yuv",
           "-c:v","libaom-av1","-crf","0","-g","1",*options,name)
        actual=rig.example("rgb",name)
        expected=bytearray()
        for start in range(0,len(raw),size+uv*2):
            for i in range(size):
                j=start+size+(i//w//2)*stride+i%w//2
                y=298*(raw[start+i]-16)+128
                u,v=raw[j]-128,raw[j+uv]-128
                expected.extend(
                    max(0, min(255, x >> 8))
                    for x in (y + 409 * v, y - 100 * u - 208 * v, y + 516 * u)
                )
        assert actual==expected,name
        rig.example("seek",name)
        print(name,"partitioned AV1 pixels and seeking OK")

    for depth in (10,12):
        name=f"av1-{depth}bit.ivf"
        rng=random.Random(142)
        data=array.array("H",(rng.getrandbits(depth) for _ in range(160*120*3)))
        (rig.root/"deep.yuv").write_bytes(data.tobytes())
        rig.ff("-f","rawvideo","-pix_fmt",
           f"yuv420p{depth}le","-s","160x120","-i","deep.yuv",
           "-c:v","libaom-av1","-crf","0","-g","1","-cpu-used","6",name)
        rig.compare_video(name,2)
        rig.example("seek",name)


def grain(rig):

    # libaom film-grain-test=1 on five identical blue frames. Every
    # seed differs, and frame two inherits the key frame's CDFs.
    (rig.root/"grain.ivf").write_bytes(vector("grain"))
    rig.compare_video("grain.ivf",5)
    rig.example("seek","grain.ivf")


def filtered(rig):

    # libaom 3.12.1 CRF 32 (0x67bb9d), filtered intra CRF 43 (0xe03298).
    # Keep the encoder's transform and filter decisions stable across CI.
    # CRF 25 fixtures cover chroma gradients and mixed 16x16 intra modes.
    # The 80x80 CRF 20 clips exercise split luma and diagonal prediction.
    # Hard edges exercise quantized palettes and 8x16 / 16x8 blocks.
    # testsrc, Mandelbrot and testsrc2 exercise single-axis residuals,
    # rectangular edge extension and chroma shared by 4x4 luma blocks.
    for vector,(depth,w,h,encoded) in enumerate([
        (8,32,32,
         "REtJRgAAIABBVjAxIAAgABkAAAABAAAAAQAAAAAAAAAhAAAAAAAAAAAAAAASAAoK"
         "AAAAAif+bXyAIDIREADWAAACgAAAEKOn6sUV5Mg="),
        (8,160,120,
         "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAAQAAAAAAAAAmAAAAAAAAAAAAAAASAAoK"
         "AAAAA7T/c2vkATIWEACQAAAAoAAgAcTI3MljTSl8pkZXJg=="),
        (10,64,64,
         "REtJRgAAIABBVjAxQABAABkAAAABAAAAAQAAAAAAAAAgAAAAAAAAAAAAAAASAAoK"
         "AAAAAq//m18oCDIQEADAAAACgAAACgGaP5ElEg=="),
        (12,32,32,
         "REtJRgAAIABBVjAxIAAgABkAAAABAAAAAQAAAAAAAAAgAAAAAAAAAAAAAAASAAoK"
         "QAAAAif+bXyxhDIQEADAAAACgAAAAuWGF2eu9A=="),
        (12,96,96,
         "REtJRgAAIABBVjAxYABgABkAAAABAAAAAQAAAAAAAAA+AAAAAAAAAAAAAAASAAoL"
         "QAAAAzX75tfLGEAyLRQAIyAAgghCS64ADyb2AlCCVsj6KcUrZN56gte9/pDkJIvj"
         "gxfmC8+e1GlSgA=="),
        (8,96,96,
         "REtJRgAAIABBVjAxYABgABkAAAABAAAAAQAAAAAAAAA2AAAAAAAAAAAAAAASAAoK"
         "AAAAAzX75tfIAjImFAAjIAAAJAAgFVyV/7B8cedv2GVi3Vg2O0b7zpxUz9HmOhrb"
         "J5g="),
        (8,64,64,
         "REtJRgAAIABBVjAxQABAABkAAAABAAAAAQAAAAAAAAAmAAAAAAAAAAAAAAASAAoK"
         "AAAAAq//m18gCDIWEACyAAACSwAACtB+5BP1Gwm/YU9oQA=="),
        (10,160,160,
         "REtJRgAAIABBVjAxoACgABkAAAABAAAAAQAAAAAAAABlAAAAAAAAAAAAAAASAAoL"
         "AAAAA7z8+bXygIAyVBAAjIAAAJAAAArQfuQSrpNQ7W0M2TZS3vyVeGlyJJOgpjd5"
         "Uset+9FSX7jZ0lzPfZVr0nNZosSw9qDAetBYHmjS1nNlT9vYgUwWTbi5N+GBrMmh"
         "PQ=="),
        (12,80,80,
         "REtJRgAAIABBVjAxUABQABkAAAABAAAAAQAAAAAAAAAuAAAAAAAAAAAAAAASAAoL"
         "QAAAAzT55tfLGEAyHRQAIoAAggACS4AADyb7UYEwus9mn6V0B/DOkhIQ"),
        (8,80,80,
         "REtJRgAAIABBVjAxUABQABkAAAABAAAAAQAAAAAAAAApAAAAAAAAAAAAAAASAAoK"
         "AAAAAzT55tfIAjIZFAAigAAAJAAIA2RpjRp3uPjdjaavr7mVoA=="),
        (8,64,64,
         "REtJRgAAIABBVjAxQABAABkAAAABAAAAAQAAAAAAAAAnAAAAAAAAAAAAAAASAAoK"
         "AAAAAq//m18gCDIXFAAsgAAAkAAg2HW8ixU9ARjAN5VGPoA="),
        (8,32,32,
         "REtJRgAAIABBVjAxIAAgABkAAAABAAAAAQAAAAAAAAAkAAAAAAAAAAAAAAASAAoK"
         "AAAAAif+bXyAIDIUFAA0AAAAoAAgxXdYrSnr6FI8E0A="),
        (8,16,16,
         "REtJRgAAIABBVjAxEAAQABkAAAABAAAAAQAAAAAAAAAgAAAAAAAAAAAAAAASAAoK"
         "AAAAAZ/5tfIAgDIQFAA0AAAAoAAAo+dHlw18sA=="),
        (8,32,32,
         encoded_vector("filtered32")),
        (8,128,128,
         encoded_vector("filtered128")),
        (8,64,64,
         encoded_vector("filtered64")),
        (8,256,256,
         encoded_vector("filtered256")),
    ]):
        name=f"quant-{vector}-{depth}-{w}.ivf"
        (rig.root/name).write_bytes(base64.b64decode(encoded))
        raw=rig.ff("-i",name,"-f","rawvideo","-")
        if depth>8:
            assert len(raw)==w*h*3 and rig.native(name)==raw,name
            rig.example("seek",name)
            continue
        assert len(raw)==w*h*3//2
        expected=bytearray()
        for i in range(w*h):
            k=w*h+(i//w//2)*(w//2)+(i%w)//2
            y=298*(raw[i]-16)+128
            u,v=raw[k]-128,raw[k+w*h//4]-128
            expected.extend(
                max(0, min(255, x >> 8))
                for x in (y + 409 * v, y - 100 * u - 208 * v, y + 516 * u)
            )
        assert rig.example("rgb",name)==expected
        rig.example("seek",name)
        print(name,"quantized AV1 pixels and seeking OK")


def gradients(rig):

    # Quantized SMPTE bars with five prediction-only pictures and deblocking.
    (rig.root/"predicted.ivf").write_bytes(vector("predicted"))
    rig.compare_video("predicted.ivf",6)
    rig.example("seek","predicted.ivf")
    # Moving quantized gradients with nonzero inter residuals (libaom, lag 0).
    (rig.root/"gradient-2.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAAAfAAAAAAAAAAAAAAASAAoK"
        "AAAAA7T/c2vkATIPEACCYAAAgAAAABqvNTKoPAAAAAEAAAAAAAAAEgAyODADgIAA"
        "AEaGYAAAguAIAMJQSMYzkrHeLIIU3h7Xvak7o7C9qdDIvzuDK0vU5c1jTH1Gh1h5"
        "VInAQgAAAAIAAAAAAAAAEgAyPjAEwQACAEaGYAAAgAAIAMni7gGjF0McoX3ZLqhX"
        "hmU990GsYNFn64Hra+5EB5znnEIp1lQjWiJk0hliB0B1QwAAAAMAAAAAAAAAEgAy"
        "PzAGwgQEAEaGYAAAguAIAMpOHGD9IPJJgb8BZg/AlhUr1HENl7oHrRZIpbfZlmj/"
        "JIFvX3saDOoi5Qe4ibSXhA=="
    ))
    rig.compare_video("gradient-2.ivf",4)
    rig.example("seek","gradient-2.ivf")
    (rig.root/"gradient-4.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAABJAAAAAAAAAAAAAAASAAoK"
        "AAAAA7T/c2vkATI5EACGoAAAhuAAAgJ+rnObjzdxHvlpUVQjb9iEQOCSl8RqhjKy"
        "kO8u6481sHvRBTd4+Tz134zX4yvgIQAAAAEAAAAAAAAAEgAyHTADgIAAAEaOgAgg"
        "AAkAAIAAEBJHplFB4/9+Y7CAKgAAAAIAAAAAAAAAEgAyJjAEwQACAEaKAAggAAkC"
        "AIAAT3yOdlEiEPRWw3eBqO15Ap9dFFaAHwAAAAMAAAAAAAAAEgAyGzAGwgQEAEaK"
        "AAggAAkuAIAAY1nOPoEX3Dp1LA=="
    ))
    rig.compare_video("gradient-4.ivf",4)
    rig.example("seek","gradient-4.ivf")
    (rig.root/"gradient-5.ivf").write_bytes(vector("gradient-5"))
    rig.compare_video("gradient-5.ivf",4)
    rig.example("seek","gradient-5.ivf")


def quantization(rig):

    # testsrc2, 160x120, libaom CRF 40, lag 0. Intra transforms inside
    # inter pictures inherit probabilities with fresh adaptation counters.
    (rig.root/"quant-motion.ivf").write_bytes(vector("quant-motion"))
    rig.compare_video("quant-motion.ivf",12)
    rig.example("seek","quant-motion.ivf")

    # Each inter packet decodes a hidden picture and shows its refreshed slot.
    (rig.root/"stored.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAABAAAAAAAAABJAAAAAAAAAAAAAAASAAoK"
        "AAAAA7T/c2vkATI5EACGoAAAhuAAAgJ+rnObjzdxHvlpUVQjb9iEQOCSl8RqhjKy"
        "kO8u6481sHvRBTd4+Tz134zX4yvgJAAAAAEAAAAAAAAAEgAyHSgBwEAAACNHQAQQ"
        "AASAAEAAEBJHplFB4/9+Y7CAGgGYLQAAAAIAAAAAAAAAEgAyJigCYIABACNFAAQQ"
        "AASBAEAAT3yOdlEiEPRWw3eBqO15Ap9dFFaAGgGoIgAAAAMAAAAAAAAAEgAyGygD"
        "YQICACNFAAQQAASXAEAAY1nOPoEX3Dp1LBoBuA=="
    ))
    rig.compare_video("stored.ivf",4)
    rig.example("seek","stored.ivf")

    # libaom deltaq-mode=2 changes superblock quantizers in both frame types.
    (rig.root/"adaptive-q.ivf").write_bytes(vector("adaptive-q"))
    rig.compare_video("adaptive-q.ivf",6)
    rig.example("seek","adaptive-q.ivf")


def pairs(rig):

    # Static bars, alternate references, hidden frames and dual-reference skip.
    (rig.root/"skip-pair.ivf").write_bytes(vector("skip-pair"))
    rig.compare_video("skip-pair.ivf",20)
    rig.example("seek","skip-pair.ivf")
    # Moving gradients, paired temporal motion and subpixel prediction.
    (rig.root/"paired-2.ivf").write_bytes(vector("paired-2"))
    rig.compare_video("paired-2.ivf",20)
    rig.example("seek","paired-2.ivf")
    (rig.root/"paired-3.ivf").write_bytes(vector("paired-3"))
    rig.compare_video("paired-3.ivf",20)
    rig.example("seek","paired-3.ivf")
    # libaom lookahead, explicit compound references and difference masks.
    (rig.root/"explicit-pair.ivf").write_bytes(vector("explicit-pair"))
    rig.compare_video("explicit-pair.ivf",20)
    rig.example("seek","explicit-pair.ivf")
    (rig.root/"compound-motion.ivf").write_bytes(vector("compound-motion"))
    rig.compare_video("compound-motion.ivf",20)
    rig.example("seek","compound-motion.ivf")


def restoration(rig):
    # Single-tile AV1 restoration, including shared chroma on narrow palettes.
    (rig.root/"wiener.ivf").write_bytes(vector("wiener"))
    rig.compare_video("wiener.ivf",1)
    rig.example("seek","wiener.ivf")
    (rig.root/"guided.ivf").write_bytes(base64.b64decode(
        "REtJRgAAIABBVjAxoAB4ABkAAAABAAAAAQAAAAAAAACHAAAAAAAAAAAAAAASAAoK"
        "AAAAA7T/d//mATJ3EACUAAABIOZnQNjCO7Xzw/s34VKOjPpdh/fUyrFpFlYcsMn/"
        "/b1Fm9bCZ9L5cM79hBQW3h0efh7h+88XCYEI0R2F+PwTSJpMQ2O0JXx+whOTJ7f3"
        "tcn+zgVn5tagHpJ4bbuJRNSpCPvcryvOiDs+OLf0SSRpmVw="
    ))
    rig.compare_video("guided.ivf",1)
    rig.example("seek","guided.ivf")
    (rig.root/"narrow-palette.ivf").write_bytes(vector("narrow-palette"))
    rig.compare_video("narrow-palette.ivf",1)
    rig.example("seek","narrow-palette.ivf")
    # Chroma-from-luma uses the full transform at the cropped lower edge.
    (rig.root/"edge-cfl.ivf").write_bytes(vector("edge-cfl"))
    rig.compare_video("edge-cfl.ivf",1)
    rig.example("seek","edge-cfl.ivf")


def sparse(rig):

    # Sparse luma and chroma changes across three predicted pictures.
    # With libaom 3.12.1, blocks select both LAST and GOLDEN references.
    rng=random.Random(1008)
    frame=bytearray(rng.randbytes(28800))
    raw=bytearray(frame)
    for _ in range(3):
        for _ in range(60):
            frame[rng.randrange(len(frame))]=rng.randrange(256)
        raw.extend(frame)
    (rig.root/"delta.yuv").write_bytes(raw)
    rig.ff("-f","rawvideo","-pix_fmt","yuv420p","-s","160x120","-i","delta.yuv",
       "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
       "-cpu-used","6","delta.ivf")
    rig.compare_video("delta.ivf",4)
    rig.example("seek","delta.ivf")


def motion(rig):

    # Four libaom frames of random vertical bars scrolling left by
    # four pixels per frame, with replicated right-edge samples.
    (rig.root/"scroll.ivf").write_bytes(vector("scroll"))
    rig.compare_video("scroll.ivf",4)
    rig.example("seek","scroll.ivf")

    # Three-pixel shifts of random vertical stripes exercise mixed
    # intra/inter blocks and odd chroma motion in libaom 3.12.1.
    rng=random.Random(110)
    planes=[bytes(rng.randrange(256) for _ in range(n)) for n in (160,80,80)]
    raw=bytearray()
    for j in range(4):
        for p,line in enumerate(planes):
            shift=(3*j+(p!=0))>>(p!=0)
            raw.extend((line[:1]*shift+line[:len(line)-shift])*(120>>(p!=0)))
    (rig.root/"mixed.yuv").write_bytes(raw)
    rig.ff("-f","rawvideo","-pix_fmt","yuv420p","-s","160x120","-i","mixed.yuv",
       "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
       "-cpu-used","6","mixed.ivf")
    rig.compare_video("mixed.ivf",4)
    rig.example("seek","mixed.ivf")


def warped_motion(rig):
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
    (rig.root/"diag.yuv").write_bytes(b"".join(raw))
    rig.ff("-f","rawvideo","-pix_fmt","yuv420p","-s","64x64","-i","diag.yuv",
       "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
       "-cpu-used","6","diag.ivf")
    def check_small_av1(name,frames):
        expected=bytearray()
        for frame in frames:
            for i in range(4096):
                j=4096+(i//128)*32+(i%64)//2
                y=298*(frame[i]-16)+128
                u,v=frame[j]-128,frame[j+1024]-128
                expected.extend(
                    max(0, min(255, x >> 8))
                    for x in (y + 409 * v, y - 100 * u - 208 * v, y + 516 * u)
                )
        assert rig.example("rgb",name)==expected,name
        rig.example("seek",name)
        print(name,"AV1 motion and seeking OK")

    check_small_av1("diag.ivf",raw)

    # libaom testsrc2, CRF 25, no lookahead. Temporal candidates precede
    # outer spatial neighbors when their weights tie in the last picture.
    (rig.root/"motion-order.ivf").write_bytes(vector("motion-order"))
    motion=rig.ff("-i","motion-order.ivf","-f","rawvideo","-")
    assert len(motion)==6144*4
    check_small_av1(
        "motion-order.ivf",
        [motion[i : i + 6144] for i in range(0, len(motion), 6144)],
    )

    # Synthetic color bars with shared chroma deltas, distinct U/V offsets
    # and a negative luma delta that clips to quantizer index zero.
    for case,encoded in enumerate((
        (
            encoded_vector("delta-u")
        ),
        (
            encoded_vector("delta-v")
        ),
        (
            encoded_vector("delta-y")
        ),
    )):
        name=f"offsets-{case}.ivf"
        (rig.root/name).write_bytes(base64.b64decode(encoded))
        samples=rig.ff("-i",name,"-f","rawvideo","-")
        assert len(samples)==4*6144
        check_small_av1(
            name, [samples[i : i + 6144] for i in range(0, len(samples), 6144)]
        )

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
        (rig.root/"overlap.yuv").write_bytes(b"".join(raw))
        rig.ff("-f","rawvideo","-pix_fmt",
           "yuv420p","-s","64x64","-i","overlap.yuv",
           "-c:v","libaom-av1","-crf","0","-g","10","-lag-in-frames","0",
           "-cpu-used",str(case%4),
           "-aom-params","enable-obmc=1:enable-global-motion=0",name)
        check_small_av1(name,raw)


def reuse(rig):
    # Two independent libaom lossless GOPs (blue, yellow), five frames
    # each. The non-key frames use inherited CDFs and zero-motion skips.
    (rig.root/"reuse.ivf").write_bytes(vector("reuse"))
    for name in ("reuse.ivf","reuse.webm","reuse.mp4"):
        if name!="reuse.ivf":
            rig.ff("-i","reuse.ivf","-c","copy",name)
        rig.compare_video(name,10)
        rig.example("seek",name)

    # Check both combined FRAME and separate FRAME_HEADER + TILE_GROUP OBUs.
    for groups in (1,4):
        name=f"tilegroups-{groups}.ivf"
        rig.ff("-f","lavfi","-i","testsrc2=size=512x384:rate=4","-frames:v","2",
           "-c:v","libaom-av1","-g","1","-crf","0",
           "-cpu-used","6","-tiles","2x2",
           "-aom-params",f"sb-size=128:num-tile-groups={groups}",name)
        rig.example("seek",name)
        if groups==1:
            tiled=rig.example("rgb",name)
            assert len(tiled)==512*384*3*2
        else:
            assert rig.example("rgb",name)==tiled
    for name, options in [
        ("tiled.webm", []),
        ("tiled.mkv", []),
        ("tiled.mp4", []),
        ("tiled-frag.mp4", ["-movflags", "frag_keyframe+empty_moov"]),
    ]:
        rig.ff("-i","tilegroups-1.ivf","-c","copy",*options,name)
        assert rig.example("rgb",name)==tiled
        rig.example("seek",name)
    print(
        "AV1 128x128 superblocks, four tiles, "
        "separate groups and container seeking OK"
    )
