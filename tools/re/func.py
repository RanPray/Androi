# The code of functions in a dyld shared cache, with the names of what they call.
# func.py <cache dir> <most instructions> <part of a symbol>...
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
    i = text.find(q)
    while i >= 0: found.add(text.rfind(b"\0", 0, i) + 1); i = text.find(q, i + 1)
def string(a):
    s = read(a, 80).split(b"\0")[0]
    return s.decode() if len(s) > 2 and all(32 <= c < 127 for c in s) else None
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
            args = args[:g.start()] + hex(v); more = name(known[v]) if v in known else ""
        if op == "adrp": page[args.split(",")[0]] = int(args.split(",")[1].split()[0], 16) - (here & ~0xfff) + (a + here & ~0xfff)
        if (g := re.match(r"(x\d+), (x\d+), #0x([0-9a-f]+)$", args)) and op == "add" and g[2] in page:
            v = page[g[2]] + int(g[3], 16); more = string(v) or string((struct.unpack("<Q", read(v + 16, 8).ljust(8, b"\0"))[0] & 0x3ffffffff) + 0x180000000) or hex(v)
        print(hex(a + here), op, args, more)
