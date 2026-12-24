# The code of functions in a dyld shared cache, with the names of what they call.
# func.py <cache dir> <most instructions> <part of a symbol>...
# An address (0x...) in the place of a symbol: only the name of the function that it is in.
import glob, mmap, os, struct, subprocess, sys, tempfile
import re
folder, most = sys.argv[1], int(sys.argv[2])
files = [f for f in sorted(glob.glob(folder + "/dyld_shared_cache_arm64e*")) if not f.endswith((".map", ".atlas", ".symbols"))]
maps = []
for f in files:
    with open(f, "rb") as h:
        head = h.read(0x18)
        if head[:6] != b"dyld_v": continue
        at, n = struct.unpack("<II", head[0x10:0x18])
        h.seek(at)
        maps += [struct.unpack("<QQQII", h.read(32))[:3] + (f,) for _ in range(n)]
def read(a, n):
    for start, size, off, f in maps:
        if start <= a < start + size:
            with open(f, "rb") as h:
                h.seek(off + a - start)
                return h.read(min(n, start + size - a))
    return b""
m = mmap.mmap(os.open(glob.glob(folder + "/*.symbols")[0], os.O_RDONLY), 0, access=mmap.ACCESS_READ)
o, = struct.unpack("<Q", m[0x48:0x50])
at, count, names, size = struct.unpack("<4I", m[o:o + 16])
text = m[o + names:o + names + size]
name = lambda x: text[x:text.index(b"\0", x)].decode(errors="replace")
want, known = [q.encode() for q in sys.argv[3:]], {}
for x, _, _, _, v in struct.iter_unpack("<IBBHQ", m[o + at:o + at + count * 16]): known.setdefault(v, x)
places = sorted(known)
import bisect
found = set()
for q in want:
    if q.startswith(b"0x"):
        i = bisect.bisect_right(places, int(q, 16)) - 1
        if i >= 0: print(q.decode(), name(known[places[i]]), "+", hex(int(q, 16) - places[i]))
        continue
    i = text.find(q)
    while i >= 0: found.add(text.rfind(b"\0", 0, i) + 1); i = text.find(q, i + 1)
def string(a):
    s = read(a, 80).split(b"\0")[0]
    return s.decode() if len(s) > 2 and all(32 <= c < 127 for c in s) else None
def pointer(a):
    b = read(a, 8)
    return (struct.unpack("<Q", b)[0] & 0x3ffffffff) + 0x180000000 if len(b) == 8 else 0
def constant(a, deep=2):  # a string, a CFString, or a pointer to one
    if not a or deep < 0: return None
    return string(a) or string(pointer(a + 16)) or constant(pointer(a), deep - 1)
def selector(a):  # an Objective-C message stub: adrp x1, then add or ldr x1
    b = read(a, 16)
    w = struct.unpack("<4I", b) if len(b) == 16 else ()
    for i, x in enumerate(w[:2]):
        if x & 0x9f00001f != 0x90000001: continue
        far = (x >> 5 & 0x7ffff) << 2 | x >> 29 & 3
        page = (a + 4 * i & ~0xfff) + ((far - (1 << 21) if far >> 20 else far) << 12)
        for y in w[i + 1:]:
            if y & 0xffc003ff == 0x91000021: return "SEL " + (string(page + (y >> 10 & 0xfff)) or "?")
            if y & 0xffc003ff == 0xf9400021: return "SEL " + (string(pointer(page + ((y >> 10 & 0xfff) << 3))) or "?")
    return ""
for a in [v for v in places if known[v] in found]:
    n = places[bisect.bisect_right(places, a)] - a
    print("==", hex(a), name(known[a]), n // 4)
    with tempfile.NamedTemporaryFile() as t:
        t.write(read(a, min(n, most * 4))); t.flush()
        out = subprocess.run(["objdump", "-D", "-b", "binary", "-m", "aarch64", "--no-show-raw-insn", t.name], capture_output=True, text=True).stdout
    page = {}
    for l in out.splitlines():
        p = l.strip().split("\t")
        if len(p) < 2 or not re.match("[0-9a-f]+:$", p[0]): continue
        op, args = p[1].strip(), p[2].split("//")[0].strip() if len(p) > 2 else ""
        more, here = "", int(p[0][:-1], 16)  # objdump thinks that the function begins at 0
        if op[:2] in ("b", "bl", "b.", "cb", "tb") and (g := re.search(r"0x([0-9a-f]+)( <.*>)?$", args)):
            v = a + int(g[1], 16) & (1 << 64) - 1
            args = args[:g.start()] + hex(v); more = name(known[v]) if v in known else selector(v) if op == "bl" else ""
        if op == "adrp": page[args.split(",")[0]] = int(args.split(",")[1].split()[0], 16) - (here & ~0xfff) + (a + here & ~0xfff)
        if (g := re.match(r"(x\d+), (x\d+), #0x([0-9a-f]+)$", args)) and op == "add" and g[2] in page:
            v = page[g[2]] + int(g[3], 16); more = constant(v, 0) or hex(v)
        if op == "ldr" and (g := re.match(r"x\d+, \[(x\d+), #(0x[0-9a-f]+|\d+)\]$", args)) and g[1] in page:
            more = constant(pointer(page[g[1]] + int(g[2], 0))) or ""
        print(hex(a + here), op, args, more)
