#!/usr/bin/env python3
"""Copies one member out of a remote IPSW with HTTP range requests (for CI: the restore ramdisk,
176 MB, instead of the whole 8.7 GB). Usage: fetch-member.py URL MEMBER OUT"""
import shutil
import sys
import urllib.request
import zipfile


class Remote:
    def __init__(self, url):
        self.url, self.pos = url, 0
        with urllib.request.urlopen(urllib.request.Request(url, method="HEAD")) as r:
            self.size = int(r.headers["Content-Length"])

    def seekable(self):
        return True

    def tell(self):
        return self.pos

    def seek(self, off, whence=0):
        self.pos = [off, self.pos + off, self.size + off][whence]
        return self.pos

    def read(self, n=-1):
        if n < 0:
            n = self.size - self.pos
        if n == 0 or self.pos >= self.size:
            return b""
        end = min(self.pos + n, self.size) - 1
        req = urllib.request.Request(self.url, headers={"Range": f"bytes={self.pos}-{end}"})
        with urllib.request.urlopen(req) as r:
            data = r.read()
        self.pos += len(data)
        return data


url, member, out = sys.argv[1:4]
with zipfile.ZipFile(Remote(url)) as z, z.open(member) as src, open(out, "wb") as dst:
    shutil.copyfileobj(src, dst, 8 << 20)
