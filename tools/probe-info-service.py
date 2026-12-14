#!/usr/bin/env python3
"""Answer PES 2021's info request several different ways, and record what it asks.

The client fetches http://info.service.konami.net/<code>/info/info_<lang>.txt
before it will go online. Konami still serve that file, and it still says the
service was terminated, so a client that reads it stops there.

What is not established is what a *good* answer looks like. Three candidates,
each a different shape of "there is no bad news":

    notfound   404, as if no notice had ever been published
    empty      200 with a zero-length body
    text       200 with text, which is what a message of the day would be

`text` is known to leave the client displaying the text and going no further
(observed). The other two are why this script exists. Every request is logged
in full, because the exact path, language tag and User-Agent are facts this
project had no way to collect before a real client was pointed at it.

Not a server. One request shape, no concurrency to speak of, and it exists to
be thrown away once the answer is known and encoded in pes-service-gate.
"""
import argparse
import json
import re
import sys
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

INFO_PATH = re.compile(r"^/([A-Za-z0-9-]+)/info/info_([A-Za-z]+)\.txt$")
GATEINFO_PATH = "/ntl/api/GateInfo.php"


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _record(self, body):
        entry = {
            "t": datetime.now(timezone.utc).isoformat(),
            "method": self.command,
            "path": self.path,
            "headers": dict(self.headers),
            "body": body.decode("utf-8", "replace") if body else "",
        }
        print(json.dumps(entry), flush=True)
        if args.out:
            with open(args.out, "a") as f:
                f.write(json.dumps(entry) + "\n")

    def _handle(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
        self._record(body)

        path = self.path.split("?", 1)[0]

        # The second endpoint Friendly Match Lobby reaches. A real client sends
        # `req=00` form-encoded (observed), which carries no request to answer,
        # so anything returned here is a guess. What is not a guess is that it
        # must be short: pointed at a web page instead, the client followed the
        # redirect, read 68 kB of HTML and crashed.
        if path == GATEINFO_PATH:
            payload = args.gate.encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/x-www-form-urlencoded")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return

        match = INFO_PATH.match(path)
        if match and args.mode != "notfound":
            payload = b"" if args.mode == "empty" else args.text.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return

        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()

    do_GET = do_POST = do_HEAD = _handle


parser = argparse.ArgumentParser()
parser.add_argument("--mode", choices=["notfound", "empty", "text"], default="notfound")
parser.add_argument("--text", default="Welcome.")
parser.add_argument("--port", type=int, default=8080)
parser.add_argument("--gate", default="", help="body returned for GateInfo.php")
parser.add_argument("--out")
args = parser.parse_args()

print(f"info probe: mode={args.mode} port={args.port}", file=sys.stderr, flush=True)
ThreadingHTTPServer(("0.0.0.0", args.port), Handler).serve_forever()
