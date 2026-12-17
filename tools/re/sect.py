# Sections of a cache image: sect.py <cache-main> <image-suffix> -> name vmaddr size file fileoff
import struct, sys, glob, os
base, want = sys.argv[1], sys.argv[2]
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
        a, sz, fo = struct.unpack_from('<QQQ', rd(f, mo + i * 32, 24)); maps.append((a, sz, fo, f, fn))
def loc(addr):
    for a, sz, fo, f, fn in maps:
        if a <= addr < a + sz: return f, fo + addr - a, fn
for i in range(ic):
    addr, mt, ino, poff, pad = struct.unpack_from('<QQQII', rd(main, io + i * 32, 32))
    p = rd(main, poff, 256).split(b'\0')[0].decode()
    if not p.endswith('/' + want): continue
    f, fo, fn = loc(addr); hdr = rd(f, fo, 32 + 0x4000); ncmds = struct.unpack_from('<I', hdr, 16)[0]; o = 32
    for _ in range(ncmds):
        cmd, cs = struct.unpack_from('<II', hdr, o)
        if cmd == 0x19:
            ns = struct.unpack_from('<I', hdr, o + 64)[0]
            for s in range(ns):
                so = o + 72 + s * 80
                sn = hdr[so:so+16].rstrip(b'\0').decode(); sg = hdr[so+16:so+32].rstrip(b'\0').decode()
                va, sz = struct.unpack_from('<QQ', hdr, so + 32)
                ff, foff, fname = loc(va)
                print(sg, sn, hex(va), hex(sz), os.path.basename(fname), hex(foff))
        o += cs
