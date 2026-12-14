"""Accept TLS or plain HTTP on one port and forward it to a plain HTTP service.

PES 2013 will not fetch its terms document or authenticate over plain HTTP. It
builds those requests with INTERNET_FLAG_SECURE set -- seen in its own
`HttpOpenRequestA` flags, 0x80800000 - so the scheme in the URL list decides
nothing and the endpoint has to answer TLS. This server's HTTP side does not
speak it, so this stands in front until it does.

Both are accepted on one port because the first byte says which: 0x16 is a TLS
handshake record, and anything else is the first letter of a method name.

The certificate matters twice over, and the client reports each failure
distinctly through the compatibility layer's wininet:

  * It must carry a **DNS** subjectAltName matching the host in the URL, even
    when that host is an address. A certificate with `CN=127.0.0.1` and only
    `IP:127.0.0.1` in its SAN is rejected as CERT_E_CN_NO_MATCH (12038): once a
    SAN exists the CN is ignored, and the check looks at DNS names only.
  * Its issuer must be trusted by the prefix. Otherwise the request fails with
    CERT_TRUST_IS_UNTRUSTED_ROOT (12045). See trust-cert-in-prefix.py.

Either failure looks identical from outside: the handshake completes, no alert
is sent, and no request ever arrives.

Usage:
    tls-front.py <listen-port> <upstream-host> <upstream-port> <cert.pem> <key.pem>
"""
import socket, ssl, sys, threading

LISTEN = int(sys.argv[1])
UPSTREAM = (sys.argv[2], int(sys.argv[3]))
CERT, KEY = sys.argv[4], sys.argv[5]

ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.minimum_version = ssl.TLSVersion.TLSv1
ctx.set_ciphers("ALL:@SECLEVEL=0")
ctx.load_cert_chain(CERT, KEY)


def pump(a, b, label=None):
    first = True
    try:
        while True:
            data = a.recv(65536)
            if not data:
                break
            if first and label:
                head = data.split(b"\r\n\r\n", 1)[0].decode("latin-1")
                print(f"  {label}: {head[:600]}", flush=True)
                # The body as bytes, not as a belief about the bytes. A client
                # that rejects a reply is the one case where the wire has to be
                # read rather than reasoned about, and the front is the only
                # place that sees exactly what reached the game.
                body = data.split(b"\r\n\r\n", 1)
                if len(body) == 2 and body[1]:
                    print(f"  {label}-body[{len(body[1])}]: {body[1][:160].hex()}", flush=True)
                first = False
            b.sendall(data)
    except OSError:
        pass
    finally:
        for s in (a, b):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def handle(conn, peer):
    try:
        first = conn.recv(1, socket.MSG_PEEK)
        kind = "tls" if first == b"\x16" else "plain"
        print(f"{peer} {kind}", flush=True)
        if kind == "tls":
            conn = ctx.wrap_socket(conn, server_side=True)
        up = socket.create_connection(UPSTREAM)
        threading.Thread(target=pump, args=(conn, up, "request"), daemon=True).start()
        pump(up, conn, "response")
    except Exception as e:
        print(f"{peer} failed: {e}", flush=True)
    finally:
        try:
            conn.close()
        except OSError:
            pass


srv = socket.socket()
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("0.0.0.0", LISTEN))
srv.listen(16)
print(f"listening on {LISTEN}, forwarding to {UPSTREAM}", flush=True)
while True:
    c, a = srv.accept()
    threading.Thread(target=handle, args=(c, a), daemon=True).start()
