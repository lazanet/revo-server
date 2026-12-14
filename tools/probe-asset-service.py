#!/usr/bin/env python3
"""Log what a PES 2021 client fetches from the URL list, and answer it thinly.

`CMD_GET_URLLIST` hands the client seventeen HTTP endpoints: the EULA
documents, Steam authentication, five live-data flows, the avatar service, the
relay, the TURN server list and two assets. Nothing establishes what any of
them returns.

This answers every path with a configurable body and writes the request down.
The point is the log, not the answer: the order the client fetches them in, the
method, the headers and the body it posts are all facts this project has no
other way to collect, and they decide what has to be implemented first.

Run it where the URL list points, which is `asset_port` in the server config.
"""
import argparse
import json
import sys
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def _handle(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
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

        # The EULA paths are documents the client displays, so they get text
        # rather than the JSON everything else gets. Whether the client requires
        # any particular shape is unknown; what is being tested is whether it
        # fetches them at all.
        if self.path.startswith("/eula/"):
            payload = args.eula.encode()
            content_type = "text/plain; charset=utf-8"
        else:
            payload = args.body.encode()
            content_type = args.content_type
        self.send_response(args.status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        if payload:
            self.wfile.write(payload)

    do_GET = do_POST = do_PUT = do_HEAD = _handle


parser = argparse.ArgumentParser()
parser.add_argument("--port", type=int, default=5000)
parser.add_argument("--status", type=int, default=200)
parser.add_argument("--body", default="{}")
parser.add_argument("--content-type", default="application/json")
parser.add_argument(
    "--eula",
    default=(
        "This server is an open-source reimplementation and is not affiliated "
        "with or endorsed by Konami. It is provided for interoperability "
        "research. No warranty is given.\n"
    ),
    help="body returned for /eula/* paths",
)
parser.add_argument("--out")
args = parser.parse_args()

print(f"asset probe: port {args.port}, answering {args.status}", file=sys.stderr, flush=True)
ThreadingHTTPServer(("0.0.0.0", args.port), Handler).serve_forever()
