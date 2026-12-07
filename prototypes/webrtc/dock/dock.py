#!/usr/bin/env python3
"""Throwaway prototype: the dock on the LAN. Fetches offers from the external
server, hands them to rtc-prototype (str0m), and posts the answers back.
Only the standard library.

    PROTO_TOKEN=some-secret python3 dock.py \
        --server https://deck.example.org --display test --ip 192.168.1.20 \
        --rtc ../rtc/target/release/rtc-prototype

--ip is this host's LAN address, where phones reach it.
"""

import argparse
import json
import os
import subprocess
import threading
import time
import urllib.error
import urllib.request

TOKEN = os.environ.get("PROTO_TOKEN", "")


def request(method, url, data=None, timeout=35):
    body = None if data is None else json.dumps(data).encode()
    req = urllib.request.Request(url, data=body, method=method)
    req.add_header("X-Token", TOKEN)
    req.add_header("Content-Type", "application/json")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read()
        return r.status, (json.loads(text) if text else None)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--server", required=True)
    parser.add_argument("--display", default="test")
    parser.add_argument("--ip", required=True)
    parser.add_argument("--rtc", required=True)
    args = parser.parse_args()
    if not TOKEN:
        raise SystemExit("set PROTO_TOKEN")
    rtc = subprocess.Popen([args.rtc, args.ip], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)

    def answers():
        for line in rtc.stdout:
            offer_id, sdp = line.rstrip("\n").split("\t", 1)
            sdp = sdp.replace("\\n", "\r\n")
            started = time.time()
            try:
                request("POST", "%s/api/answer/%s" % (args.server, offer_id), {"sdp": sdp})
                print("dock: answered %s (%.0f ms)" % (offer_id, (time.time() - started) * 1e3), flush=True)
            except urllib.error.URLError as e:
                print("dock: answering %s: %s" % (offer_id, e), flush=True)

    threading.Thread(target=answers, daemon=True).start()
    print("dock: waiting for phones at %s/?d=%s" % (args.server, args.display), flush=True)
    while True:
        try:
            status, offer = request("GET", "%s/api/dock/%s" % (args.server, args.display))
        except (urllib.error.URLError, TimeoutError) as e:
            print("dock: %s" % e, flush=True)
            time.sleep(2)
            continue
        if status != 200:
            continue
        print("dock: offer %s" % offer["id"], flush=True)
        sdp = offer["sdp"].replace("\r\n", "\n").replace("\n", "\\n")
        rtc.stdin.write("%s\t%s\n" % (offer["id"], sdp))
        rtc.stdin.flush()


if __name__ == "__main__":
    main()
