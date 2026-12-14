#!/usr/bin/env python3
"""Sweep candidate info-file responses against a live client, one game session.

The client fetches `/<code>/info/info_<lang>.txt` every time the player enters
the online menu, so a session can test many candidate responses without being
restarted. This serves the next candidate on each fetch and then watches what
the client does, which is the part that was costing a relaunch per guess.

The verdict for a candidate is decided by what arrives after it:

    ADVANCED   the client went on to POST /ntl/api/GateInfo.php
    STOPPED    nothing followed before the next info fetch

Requests that repeat within `--dwell` seconds are treated as retries of the same
attempt and get the same candidate, so one trip into the menu tests one thing.

Everything is logged with timestamps to the JSONL file, and a verdict table is
printed after each attempt, so a session is readable while it runs rather than
only afterwards.
"""
import argparse
import json
import re
import sys
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

INFO_PATH = re.compile(r"^/([A-Za-z0-9-]+)/info/info_([A-Za-z]+)\.txt$")
GATEINFO_PATH = "/ntl/api/GateInfo.php"

# Each candidate is one hypothesis about what "there is no notice to show" looks
# like on the wire. Short by necessity: pointed at a 68 kB page the client
# followed the redirect, read the lot and crashed (observed), so length is a
# variable in its own right and every candidate here keeps it small.
CANDIDATES = [
    ("empty",          "text/plain",  b""),
    ("newline",        "text/plain",  b"\n"),
    ("space",          "text/plain",  b" "),
    ("zero",           "text/plain",  b"0"),
    ("nul",            "text/plain",  b"\x00"),
    ("binary4",        "text/plain",  b"\x00\x01\x02\x03"),
    ("html-empty",     "text/html",   b"<html></html>"),
    ("html-ct-text",   "text/html",   b""),
    ("json-empty",     "text/plain",  b"{}"),
    ("octet-stream",   "application/octet-stream", b""),
]


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.index = -1
        self.last_info = 0.0
        self.attempts = []          # one per candidate served

    def candidate_for_request(self, dwell):
        """Pick the candidate for an info fetch, holding steady across retries."""
        with self.lock:
            now = time.time()
            if self.index >= 0 and (now - self.last_info) < dwell:
                self.last_info = now
                return self.attempts[-1]
            self.index += 1
            if self.index >= len(CANDIDATES):
                self.index = len(CANDIDATES) - 1
            name, ctype, body = CANDIDATES[self.index]
            attempt = {"candidate": name, "content_type": ctype,
                       "length": len(body), "body": body,
                       "at": now, "advanced": False}
            self.attempts.append(attempt)
            self.last_info = now
            return attempt

    def mark_advanced(self):
        with self.lock:
            if self.attempts:
                self.attempts[-1]["advanced"] = True

    def table(self):
        with self.lock:
            rows = ["", "  candidate        ct                         len  verdict",
                    "  " + "-" * 62]
            for a in self.attempts:
                rows.append("  %-16s %-24s %4d  %s" % (
                    a["candidate"], a["content_type"], a["length"],
                    "ADVANCED -> GateInfo" if a["advanced"] else "stopped"))
            return "\n".join(rows)


state = State()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def _record(self, kind, body, served=None):
        entry = {"t": datetime.now(timezone.utc).isoformat(), "kind": kind,
                 "method": self.command, "path": self.path,
                 "headers": dict(self.headers),
                 "body": body.decode("utf-8", "replace") if body else ""}
        if served:
            entry["served"] = served
        print(json.dumps(entry), flush=True)
        if args.out:
            with open(args.out, "a") as f:
                f.write(json.dumps(entry) + "\n")

    def _send(self, code, ctype, payload):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        if payload:
            self.wfile.write(payload)

    def _handle(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
        path = self.path.split("?", 1)[0]

        if path == GATEINFO_PATH:
            self._record("gateinfo", body)
            state.mark_advanced()
            print("  >>> client ADVANCED past the info file", flush=True)
            print(state.table(), flush=True)
            self._send(200, "application/x-www-form-urlencoded", args.gate.encode())
            return

        if INFO_PATH.match(path):
            attempt = state.candidate_for_request(args.dwell)
            self._record("info", body, served=attempt["candidate"])
            print("  --- serving candidate %r (%d bytes, %s)"
                  % (attempt["candidate"], attempt["length"], attempt["content_type"]),
                  flush=True)
            print(state.table(), flush=True)
            self._send(200, attempt["content_type"], attempt["body"])
            return

        self._record("other", body)
        self._send(404, "text/plain", b"")

    do_GET = do_POST = do_HEAD = _handle


parser = argparse.ArgumentParser()
parser.add_argument("--port", type=int, default=8080)
parser.add_argument("--dwell", type=float, default=8.0,
                    help="seconds within which repeated fetches count as one attempt")
parser.add_argument("--gate", default="", help="body returned for GateInfo.php")
parser.add_argument("--out")
args = parser.parse_args()

print("info sweep: %d candidates, dwell %.1fs" % (len(CANDIDATES), args.dwell),
      file=sys.stderr, flush=True)
ThreadingHTTPServer(("0.0.0.0", args.port), Handler).serve_forever()
