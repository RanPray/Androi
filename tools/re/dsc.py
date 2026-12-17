# Find the image and file offset of addresses in a dyld shared cache (iOS 18 layout).
import struct, sys, glob, os
base = sys.argv[1]
def rd(f, off, n): f.seek(off); return f.read(n)
main = open(base, 'rb')
h = rd(main, 0, 0x200)
img_off, img_cnt = struct.unpack_from('<II', h, 0x1c0)
if img_cnt == 0: img_off, img_cnt = struct.unpack_from('<II', h, 0x18)
paths = []
for i in range(img_cnt):
    addr, mt, ino, poff, pad = struct.unpack_from('<QQQII', rd(main, img_off + i * 32, 32))
    p = rd(main, poff, 256).split(b'\0')[0].decode()
    paths.append((addr, p))
paths.sort()
# mappings of all subcaches
maps = []
for fn in sorted(glob.glob(base + '*')):
    if fn.endswith('.map') or fn.endswith('.symbols'): continue
    f = open(fn, 'rb'); hh = rd(f, 0, 0x20)
    if len(hh) < 0x20 or not hh.startswith(b'dyld'): continue
    moff, mcnt = struct.unpack_from('<II', hh, 0x10)
    for i in range(mcnt):
        b = rd(f, moff + i * 32, 24)
        if len(b) < 24: break
        a, sz, fo = struct.unpack_from('<QQQ', b)
        maps.append((a, sz, fo, fn))
for s in sys.argv[2:]:
    x = int(s, 16)
    img = max((p for p in paths if p[0] <= x), default=(0, '?'))
    m = [m for m in maps if m[0] <= x < m[0] + m[1]]
    print(hex(x), img[1], hex(x - img[0]), (os.path.basename(m[0][3]), hex(x - m[0][0] + m[0][2])) if m else '')
