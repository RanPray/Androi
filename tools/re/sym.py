# Exported symbol address in a dyld shared cache image: sym.py <cache-main> <image-substring> <symbol>...
import struct, sys, glob
base, want_img, syms = sys.argv[1], sys.argv[2], sys.argv[3:]
def rd(f, off, n): f.seek(off); return f.read(n)
main = open(base, 'rb'); h = rd(main, 0, 0x200)
io, ic = struct.unpack_from('<II', h, 0x1c0)
if ic == 0: io, ic = struct.unpack_from('<II', h, 0x18)
maps = []
for fn in sorted(glob.glob(base + '*')):
    if fn.endswith(('.map', '.symbols', '.atlas', '.json')): continue
    f = open(fn, 'rb'); hh = rd(f, 0, 0x20)
    if not hh.startswith(b'dyld'): continue
    mo, mc = struct.unpack_from('<II', hh, 0x10)
    for i in range(mc):
        a, sz, fo = struct.unpack_from('<QQQ', rd(f, mo + i * 32, 24)); maps.append((a, sz, fo, f))
def at(addr, n):
    for a, sz, fo, f in maps:
        if a <= addr < a + sz: return rd(f, fo + addr - a, n)
    raise Exception(hex(addr))
for i in range(ic):
    addr, mt, ino, poff, pad = struct.unpack_from('<QQQII', rd(main, io + i * 32, 32))
    p = rd(main, poff, 256).split(b'\0')[0].decode()
    if not p.endswith('/' + want_img): continue
    hdr = at(addr, 32); ncmds, sizecmds = struct.unpack_from('<II', hdr, 16)
    lc = at(addr + 32, sizecmds); o = 0; le = None; trie = None
    for _ in range(ncmds):
        cmd, cs = struct.unpack_from('<II', lc, o)
        if cmd == 0x19 and lc[o+8:o+24].rstrip(b'\0') == b'__LINKEDIT': le = struct.unpack_from('<QQQ', lc, o + 24)
        if cmd == 0x80000033: trie = struct.unpack_from('<II', lc, o + 8)
        if cmd == 0x80000022: trie = struct.unpack_from('<II', lc, o + 40)
        o += cs
    t = at(le[0] + trie[0] - le[2], trie[1])
    def uleb(b, o):
        r = s = 0
        while True:
            c = b[o]; o += 1; r |= (c & 0x7f) << s; s += 7
            if c < 0x80: return r, o
    def walk(o, pre, out):
        size, o2 = uleb(t, o)
        if size: fl, o3 = uleb(t, o2); out[pre] = uleb(t, o3)[0] if not fl & 8 else None
        o2 += size; n = t[o2]; o2 += 1
        for _ in range(n):
            e = t.index(b'\0', o2); lab = t[o2:e].decode(errors='replace'); o2 = e + 1
            ch, o2 = uleb(t, o2); walk(ch, pre + lab, out)
    out = {}; walk(0, "", out); print(p, len(out), file=sys.stderr)
    for s in syms:
        hits = [k for k in out if s in k]
        for k in hits[:500]: print(p, k, hex(addr + out[k]) if out[k] is not None else 'reexport')
