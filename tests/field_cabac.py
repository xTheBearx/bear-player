"""Small CABAC encoder for deterministic AVC field residual tests only."""
import ast
from pathlib import Path


def table(name):
    text = (Path(__file__).parents[1] / 'src/avc/tables.rs').read_text()
    return ast.literal_eval(
        text.split("const " + name + ":")[1].split(" = ")[1].split(";")[0]
    )


INIT, RANGE, TRANS = map(table, ('INIT', 'RANGE', 'TRANS'))

SIG, LAST = table('SIG')[1], table('LAST')


class Encoder:
    # Keep the whole arithmetic interval as Python integers, so no
    # carry propagation through already emitted bytes is necessary.
    def __init__(self, intra):
        values = INIT[0 if intra else 1]
        self.states = []
        for m, n in zip(values[::2], values[1::2]):
            p = max(1, min(126, (m * 26 >> 4) + n))
            self.states.append(2*p if p < 64 else 255-2*p)
        self.low, self.width, self.bits = 0, 510, 9

    def put(self, context, bit):
        if context is None:
            self.width -= 2
        else:
            state = self.states[context]
            self.states[context] = TRANS[state][bit]
            lps = RANGE[state//2][self.width//64 % 4]
            self.width -= lps
            if bit != state % 2:
                self.low += self.width
                self.width = lps
        while self.width < 256:
            self.low *= 2
            self.width *= 2
            self.bits += 1

    def finish(self):
        # Select the upper endpoint of the terminating interval.
        n = (self.bits+7)//8
        return ((self.low+self.width-1) << (8*n-self.bits)).to_bytes(n, 'big')

    def block(self, category, neighbors, seed):
        # One signed coefficient at a varying non-DC field scan position.
        if category != 5:
            self.put(85+4*category+neighbors, 1)
        pos = (
            (seed * 7) % 62
            if category == 5
            else seed % (3 if category == 3 else 13)
        )
        for i in range(pos+1):
            context = (
                436 + SIG[i]
                if category == 5
                else [277, 292, 306, 321, 324][category] + i
            )
            self.put(context, int(i == pos))
        self.put(
            451 + LAST[pos]
            if category == 5
            else [338, 353, 367, 382, 385][category] + pos,
            1,
        )
        base = [227,237,247,257,266,426][category]
        self.put(base+1, 1)
        self.put(base+5, 0)
        self.low = 2*self.low + (seed % 2)*self.width
        self.bits += 1


def header(put, kind, edges, large):
    """Select the macroblock prediction and transform modes."""
    left, top = edges
    intra = kind == 2
    count = left + top
    if intra:
        put(3+count, 1)
        put(None, 0)
        for i, value in enumerate([1,1,1,1,0]):
            put(6+i, value)
        put(64, 0)
    else:
        put((24 if kind else 11)+count, 0)
        if kind:
            put(27, 0)  # B_Direct_16x16
        else:
            for ctx in [14,15,16,40,47]:
                put(ctx, 0)  # P_L0_16x16 with zero motion difference
        for _ in range(4):
            put(73, 1)
        put(77+left+2*top, 1)
        put(81+left+2*top, 1)
        if large:
            put(399+count, 1)
    put(60, 0)


def chroma_blocks(enc, intra, edges, seed):
    left, top = edges
    for j in range(2):
        enc.block(3, 3 if intra else left+2*top, seed+j)
    for j in range(8):
        ctx = int(intra or left or j%2) + 2*int(intra or top or j%4>=2)
        enc.block(4, ctx, seed+j)


def payload(kind, side, large):
    intra = kind == 2
    enc = Encoder(intra)
    put = enc.put
    for mb in range(40):
        if mb:
            put(None, 0)  # preceding macroblock did not terminate the slice
        edges = int(mb % 10 != 0), int(mb >= 10)
        header(put, kind, edges, large)
        seed = mb + side + 3*kind
        if intra:
            enc.block(0, 3, seed)
        luma_blocks(enc, (intra, large), edges, seed)
        chroma_blocks(enc, intra, edges, seed)
    return enc.finish()


def luma_blocks(enc, transform, edges, seed):
    intra, large = transform
    if large and not intra:
        for block in range(4):
            enc.block(5, 0, seed + block)
        return
    left, top = edges
    for block in range(16):
        x = block%2 + 2*(block//4%2)
        y = block//2%2 + 2*(block//8)
        ctx = int(intra or left or x>0) + 2*int(intra or top or y>0)
        enc.block(1 if intra else 2, ctx, seed+block)
