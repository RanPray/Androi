#!/usr/bin/env python3
"""serve.py <folder> <port>: the UI test's web server. It knows byte ranges, which iOS's player insists on, and
prints what the page says (POST /log)."""
import http.server
import os
import re
import sys
import time

TYPES = {".html": "text/html; charset=utf-8", ".mp4": "video/mp4", ".wav": "audio/wav"}


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        path = os.path.join(sys.argv[1], os.path.basename(self.path.split("?")[0]) or "index.html")
        if not os.path.isfile(path):
            return self.answer(404, b"")
        data = open(path, "rb").read()
        kind = {"Content-Type": TYPES.get(os.path.splitext(path)[1], "application/octet-stream"), "Accept-Ranges": "bytes"}
        m = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        if not m or int(m[1]) >= len(data):
            return self.answer(200, data, kind)
        first, last = int(m[1]), min(int(m[2] or len(data) - 1), len(data) - 1)
        self.answer(206, data[first:last + 1], {**kind, "Content-Range": f"bytes {first}-{last}/{len(data)}"})

    do_HEAD = do_GET

    def do_POST(self):
        text = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode("utf-8", "replace")
        print(time.strftime("%H:%M:%S"), text, flush=True)
        self.answer(204, b"")

    def answer(self, code, data, headers={}):
        self.send_response(code)
        for k, v in {**headers, "Content-Length": len(data)}.items():
            self.send_header(k, str(v))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2])), Handler).serve_forever()
