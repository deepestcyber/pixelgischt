#!/usr/bin/env python3
"""Throwaway prototype: the external server. Serves the phone page and passes
WebRTC offers and answers between phones and a dock on the LAN. Only the
standard library. Run behind Caddy, which does HTTPS:

    PROTO_TOKEN=some-secret python3 server.py --port 8787 [--log FILE]

    deck.example.org {
        reverse_proxy 127.0.0.1:8787
    }

Phones open https://deck.example.org/?d=test
The dock polls with the same token.

Routes:
    GET  /                      the page (index.html next to this file)
    POST /api/offer/<display>   phone: {"sdp": ...} -> {"sdp": answer}, waits up to 15 s
    GET  /api/dock/<display>    dock (X-Token): waits up to 25 s, {"id", "sdp"} or 204
    POST /api/answer/<id>       dock (X-Token): {"sdp": ...}
    POST /api/log               phone: any text up to 8 KiB, appended to the log file

The log file is --log, else phones.log in $STATE_DIRECTORY (systemd), else
phones.log next to this file.
"""

import argparse
import json
import os
import secrets
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
TOKEN = os.environ.get("PROTO_TOKEN", "")
MAX_BODY = 64 * 1024
LOG = os.path.join(os.environ.get("STATE_DIRECTORY") or HERE, "phones.log")

lock = threading.Condition()
pending = {}  # display -> list of (id, sdp)
answers = {}  # id -> sdp


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        print("%s %s" % (self.address_string(), fmt % args), flush=True)

    def body(self, limit=MAX_BODY):
        n = int(self.headers.get("Content-Length") or 0)
        if n > limit:
            raise ValueError("too large")
        return self.rfile.read(n)

    def reply(self, code, data=None, kind="application/json"):
        payload = b"" if data is None else (data if isinstance(data, bytes) else json.dumps(data).encode())
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(payload)

    def authorised(self):
        return TOKEN and secrets.compare_digest(self.headers.get("X-Token", ""), TOKEN)

    def do_GET(self):
        path = self.path.split("?")[0]
        if path in ("/", "/index.html"):
            with open(os.path.join(HERE, "index.html"), "rb") as f:
                return self.reply(200, f.read(), "text/html; charset=utf-8")
        if path.startswith("/api/dock/"):
            if not self.authorised():
                return self.reply(403, {"error": "token"})
            display = path[len("/api/dock/"):]
            deadline = time.time() + 25
            with lock:
                while not pending.get(display):
                    left = deadline - time.time()
                    if left <= 0:
                        return self.reply(204)
                    lock.wait(left)
                offer_id, sdp = pending[display].pop(0)
            return self.reply(200, {"id": offer_id, "sdp": sdp})
        self.reply(404, {"error": "not found"})

    def do_POST(self):
        path = self.path.split("?")[0]
        try:
            if path.startswith("/api/offer/"):
                display = path[len("/api/offer/"):]
                sdp = json.loads(self.body())["sdp"]
                offer_id = secrets.token_hex(8)
                with lock:
                    pending.setdefault(display, []).append((offer_id, sdp))
                    lock.notify_all()
                    deadline = time.time() + 15
                    while offer_id not in answers:
                        left = deadline - time.time()
                        if left <= 0:
                            # Nobody answered: take the offer back.
                            pending[display] = [p for p in pending.get(display, []) if p[0] != offer_id]
                            return self.reply(504, {"error": "no captain answered"})
                        lock.wait(left)
                    answer = answers.pop(offer_id)
                return self.reply(200, {"sdp": answer})
            if path.startswith("/api/answer/"):
                if not self.authorised():
                    return self.reply(403, {"error": "token"})
                offer_id = path[len("/api/answer/"):]
                sdp = json.loads(self.body())["sdp"]
                with lock:
                    answers[offer_id] = sdp
                    lock.notify_all()
                return self.reply(200, {})
            if path == "/api/log":
                text = self.body(8 * 1024).decode("utf-8", "replace")
                with open(LOG, "a") as f:
                    f.write("%s %s %s\n" % (time.strftime("%F %T"), self.headers.get("X-Forwarded-For", self.address_string()), text))
                return self.reply(200, {})
        except (ValueError, KeyError) as e:
            return self.reply(400, {"error": str(e)})
        self.reply(404, {"error": "not found"})


def main():
    global LOG
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8787)
    parser.add_argument("--bind", default="127.0.0.1")
    parser.add_argument("--log", default=LOG)
    args = parser.parse_args()
    if not TOKEN:
        raise SystemExit("set PROTO_TOKEN")
    LOG = args.log
    print("phone reports go to %s" % args.log, flush=True)
    print("listening on %s:%d" % (args.bind, args.port), flush=True)
    ThreadingHTTPServer((args.bind, args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
