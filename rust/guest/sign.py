"""Ad-hoc code signature with entitlements for a Mach-O that ld64.lld left unsigned.

androk reads the identifier and entitlements (XML and DER) from it for csops; it does not check
page hashes, so the hash slots are left zero. Usage: sign.py <macho> <identifier> <entitlement>...
(each entitlement is a boolean set to true).
"""
import struct, sys

def der_len(n):
    if n < 0x80: return bytes([n])
    b = n.to_bytes((n.bit_length() + 7) // 8, 'big')
    return bytes([0x80 | len(b)]) + b

def der(tag, body): return bytes([tag]) + der_len(len(body)) + body

def blob(magic, body): return struct.pack('>II', magic, 8 + len(body)) + body

def main(path, ident, ents):
    m = bytearray(open(path, 'rb').read())
    ncmds, sizeofcmds = struct.unpack_from('<II', m, 16)
    c, first, linkedit = 32, len(m), None
    for _ in range(ncmds):
        cmd, sz = struct.unpack_from('<II', m, c)
        assert cmd != 0x1d, 'already signed'
        if cmd == 0x19:
            name = m[c + 8:c + 24].split(b'\0')[0]
            if name == b'__LINKEDIT': linkedit = c
            for s in range(struct.unpack_from('<I', m, c + 64)[0]):
                off = struct.unpack_from('<I', m, c + 72 + s * 80 + 48)[0]
                if off: first = min(first, off)
        c += sz
    assert c + 16 <= first, 'no room for LC_CODE_SIGNATURE: link with -headerpad'
    m += b'\0' * (-len(m) % 16)
    code_limit = len(m)
    keys = sorted(ents)
    xml = ('<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" '
           '"http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">\n<dict>\n'
           + ''.join(f'\t<key>{k}</key>\n\t<true/>\n' for k in keys) + '</dict>\n</plist>\n').encode()
    pairs = b''.join(der(0x30, der(0x0c, k.encode()) + der(0x01, b'\xff')) for k in keys)
    der_ents = der(0x70, der(0x02, b'\x01') + der(0xb0, pairs))
    id_off = 88
    hash_off = id_off + len(ident) + 1 + 7 * 32
    cd_body = struct.pack('>IIIIIIIBBBBI', 0x20400, 0x2, hash_off, id_off, 7, 0, code_limit, 32, 2, 0, 14, 0)
    cd_body += struct.pack('>IIIQQQQ', 0, 0, 0, 0, 0, 0x4000, 1)  # scatter, team, spare3, codeLimit64, execSeg base/limit/flags(main)
    cd = blob(0xfade0c02, cd_body + ident.encode() + b'\0' + b'\0' * (7 * 32))
    blobs = [(0, cd), (2, blob(0xfade0c01, struct.pack('>I', 0))), (5, blob(0xfade7171, xml)), (7, blob(0xfade7172, der_ents))]
    off = 12 + 8 * len(blobs)
    index, data = b'', b''
    for ty, b in blobs:
        index += struct.pack('>II', ty, off + len(data))
        data += b
    sb = struct.pack('>III', 0xfade0cc0, 12 + len(index) + len(data), len(blobs)) + index + data
    m += sb
    struct.pack_into('<IIII', m, c, 0x1d, 16, code_limit, len(sb))
    struct.pack_into('<II', m, 16, ncmds + 1, sizeofcmds + 16)
    fileoff = struct.unpack_from('<Q', m, linkedit + 40)[0]
    struct.pack_into('<Q', m, linkedit + 32, (len(m) - fileoff + 0x3fff) & ~0x3fff)  # vmsize
    struct.pack_into('<Q', m, linkedit + 48, len(m) - fileoff)  # filesize
    open(path, 'wb').write(m)

if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2], sys.argv[3:])
