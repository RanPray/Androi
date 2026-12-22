#!/usr/bin/env python3
"""arm64e.py <bundle>: makes a plain arm64 Mach-O that ld64.lld linked with -fixup_chains one that
arm64e processes load. Its code calls imports through unsigned pointers, which arm64e allows; what
iOS follows has to be signed by dyld: pointers to functions in data (key IA, no discriminator) and
the class of constant CFStrings (key DA, by address, 0x6ae1). Then the hashes of the signature."""
import hashlib
import struct
import sys

path = sys.argv[1]
f = bytearray(open(path, "rb").read())
magic, cpu, sub, kind, ncmds = struct.unpack_from("<IIIII", f)
assert (magic, cpu, sub) == (0xFEEDFACF, 0x0100000C, 0), "not a thin arm64 file"
struct.pack_into("<I", f, 8, 0x80000002)  # arm64e, the ABI's version 0

segs, sects, fixups, sign, at = [], [], None, None, 32
for _ in range(ncmds):
    cmd, size = struct.unpack_from("<II", f, at)
    if cmd == 0x19:  # LC_SEGMENT_64
        vm, _, off, _ = struct.unpack_from("<QQQQ", f, at + 24)
        segs.append((vm, off))
        for i in range(struct.unpack_from("<I", f, at + 64)[0]):
            s = at + 72 + 80 * i
            a, n = struct.unpack_from("<QQ", f, s + 32)
            sects.append((f[s:s + 16].rstrip(b"\0").decode(), a, a + n))
    elif cmd == 0x80000034:  # LC_DYLD_CHAINED_FIXUPS
        fixups = struct.unpack_from("<I", f, at + 8)[0]
    elif cmd == 0x1D:  # LC_CODE_SIGNATURE
        sign = struct.unpack_from("<I", f, at + 8)[0]
    at += size
assert segs[0][0] == 0 and fixups and sign


def section(a):
    return next((n for n, lo, hi in sects if lo <= a < hi), "")


_, starts, imports, symbols, count, form, _ = struct.unpack_from("<IIIIIII", f, fixups)
assert form == 1
names = []
for i in range(count):
    n = fixups + symbols + (struct.unpack_from("<I", f, fixups + imports + 4 * i)[0] >> 9)
    names.append(f[n:f.index(0, n)].decode())
signed = 0
for i in range(struct.unpack_from("<I", f, fixups + starts)[0]):
    seg = struct.unpack_from("<I", f, fixups + starts + 4 + 4 * i)[0]
    if not seg:
        continue
    seg += fixups + starts
    _, page, fmt, _, _, pages = struct.unpack_from("<IHHQIH", f, seg)
    assert fmt in (2, 6), fmt  # DYLD_CHAINED_PTR_64(_OFFSET): the same for an image based at 0
    struct.pack_into("<H", f, seg + 6, 12)  # DYLD_CHAINED_PTR_ARM64E_USERLAND24
    for p in range(pages):
        first = struct.unpack_from("<H", f, seg + 22 + 2 * p)[0]
        if first == 0xFFFF:
            continue
        a = segs[i][1] + p * page + first
        while True:
            v = struct.unpack_from("<Q", f, a)[0]
            here, step = section(segs[i][0] + a - segs[i][1]), v >> 51 & 0xFFF
            assert step % 2 == 0
            if v >> 63:
                target, addend = v & 0xFFFFFF, v >> 24 & 0xFF
                new = target | addend << 32 | 1 << 62
                if names[target] == "___CFConstantStringClassReference":
                    new, signed = target | 0x6AE1 << 32 | 1 << 48 | 2 << 49 | 3 << 62, signed + 1
            else:
                target, high = v & 0xFFFFFFFFF, v >> 36 & 0xFF
                new = target | high << 43
                if section(target) == "__text":
                    new, signed = target | 1 << 63, signed + 1
            struct.pack_into("<Q", f, a, new | step // 2 << 51)
            if not step:
                break
            a += step * 4

# The ad hoc signature: SHA-256 of every page the CodeDirectory lists.
n = struct.unpack_from(">I", f, sign + 8)[0]
dirs = [struct.unpack_from(">II", f, sign + 12 + 8 * i)[1] for i in range(n)]
d = next(sign + o for o in dirs if struct.unpack_from(">I", f, sign + o)[0] == 0xFADE0C02)
hashes, slots, limit = struct.unpack_from(">I", f, d + 16)[0], *struct.unpack_from(">II", f, d + 28)
size, page = f[d + 36], 1 << f[d + 39]
assert size == 32
for i in range(slots):
    f[d + hashes + 32 * i:d + hashes + 32 * i + 32] = hashlib.sha256(f[i * page:min((i + 1) * page, limit)]).digest()
open(path, "wb").write(f)
print(f"{path}: arm64e, {signed} signed pointers")
