"""Exercise the real Rust update probe through an isolated HTTP CONNECT proxy.

Build with cargo build --locked --manifest-path crates/herdr-cn-update/Cargo.toml --example probe
then run python3 scripts/check-update-tls.py PATH_TO_PROBE [--live].
The default checks only a local untrusted TLS peer. --live also downloads the
public signed release twice and fails each individual TLS hop in turn.
On Windows --live --winhttp also runs the native recovery GET through a
fresh tunnel. It injects only the curl error, never a certificate verdict.
Requires Python 3.11+ and OpenSSL 3+. Never installs certificates or uses a
real profile. Only public host names and test stages are printed.
"""
import argparse
import json
import os
import re
import sys
from pathlib import Path
import select
import socket
import socketserver
import ssl
import subprocess
import tempfile
import threading

GITHUB = "github.com"
ASSETS = "release-assets.githubusercontent.com"
STAGES = [
    (GITHUB, "Manifest", "Initial request"),
    (GITHUB, "Manifest", "Redirect 1"),
    (ASSETS, "Manifest", "Redirect 2"),
    (GITHUB, "Update archive", "Initial request"),
    (ASSETS, "Update archive", "Redirect 1"),
]


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def untrusted_peer(folder):
    cert, key = folder / "test.pem", folder / "key.pem"
    subprocess.run([
        "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-subj", "/CN=herdr.invalid", "-addext", "basicConstraints=critical,CA:FALSE",
        "-addext", f"subjectAltName=DNS:{GITHUB},DNS:{ASSETS}", "-keyout", key, "-out", cert,
    ], check=True, stderr=subprocess.DEVNULL)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    key.unlink()
    return context


class Tunnel(socketserver.BaseRequestHandler):
    def handle(self):
        client = self.request
        client.settimeout(15)
        request = bytearray()
        while b"\r\n\r\n" not in request:
            data = client.recv(1024)
            check(data and len(request) < 8192, "Malformed CONNECT")
            request.extend(data)
        check(b"authorization:" not in request.lower(), "Unexpected credentials")
        method, address, _ = request.split(b"\r\n")[0].split()
        host, port = address.decode("ascii").split(":")
        check(method == b"CONNECT" and host in (GITHUB, ASSETS) and port == "443", "Unexpected target")
        server = self.server
        server.hosts.append(host)
        client.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        if len(server.hosts) == server.reject:
            try:
                with server.peer.wrap_socket(client, server_side=True) as tls:
                    check(not tls.recv(1), "Request sent to an untrusted server")
            except (ssl.SSLError, ConnectionResetError):
                pass
            return
        check(server.reject is None or len(server.hosts) < server.reject, "Unexpected retry")
        # Pass valid HTTPS through untouched. Do not log or inspect signed URLs.
        with socket.create_connection((host, 443), timeout=15) as origin:
            while True:
                ready = select.select([client, origin], [], [], 30)[0]
                check(ready, "Tunnel timeout")
                try:
                    for src in ready:
                        data = src.recv(65536)
                        if not data:
                            return
                        (origin if src is client else client).sendall(data)
                except (ConnectionResetError, ConnectionAbortedError, BrokenPipeError) as closed:
                    # WinHTTP can close a redirect without draining its body.
                    # Only the client can decide if the response was complete:
                    # require the exact CONNECT sequence and verified bytes below.
                    print("Tunnel closed:", type(closed).__name__, closed.errno)
                    return


class Proxy(socketserver.ThreadingTCPServer):
    def handle_error(self, request, client_address):
        error = sys.exc_info()[1]
        print("Tunnel error:", type(error).__name__, getattr(error, "errno", None))
        self.failed = True  # Do not dump exceptions with connection details.


def exercise(probe, folder, peer, reject):
    with Proxy(("127.0.0.1", 0), Tunnel) as proxy:
        proxy.hosts, proxy.peer, proxy.reject, proxy.failed = [], peer, reject, False
        address = f"http://127.0.0.1:{proxy.server_address[1]}"
        config = {"mode": "http", "address": address}
        (folder / "update-network.json").write_text(json.dumps(config), encoding="utf-8")
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        try:
            env = dict(os.environ, NO_PROXY="*", HTTPS_PROXY="http://127.0.0.1:1",
                       CURL_CA_BUNDLE=str(folder / "test.pem"))
            p = subprocess.run([probe, "--profile", folder], env=env, capture_output=True, timeout=180)
        finally:
            proxy.shutdown()
    check(not proxy.failed, "Proxy failure or unexpected retry")
    check(proxy.hosts == [host for host, *_ in STAGES[:reject]], "Unexpected proxy route")
    check(not list(folder.glob(".update-probe-*")), "Unremoved download files")
    if reject is None:
        check(p.returncode == 0 and b"verified" in p.stdout, "Signed update via proxy failed")
        print("Verified manifest and archive through HTTP CONNECT")
        return
    host, resource, phase = STAGES[reject - 1]
    err = p.stderr.decode("utf-8", "replace")
    check(p.returncode != 0 and all(x in err for x in (host, resource, phase, "CONNECT 200", "HTTP 000")),
          "Untrusted certificate failure missing or misclassified")
    check(any(code in err for code in ("curl 60", "curl 35")), "Expected TLS rejection")
    check(not any(x in err for x in (address, "https://", "?", "127.0.0.1")), "Unredacted diagnostic")
    print(f"Rejected untrusted TLS peer · {resource} · {phase} · {host}")


def winhttp(peer, reject):
    with Proxy(("127.0.0.1", 0), Tunnel) as proxy:
        proxy.hosts, proxy.peer, proxy.reject, proxy.failed = [], peer, reject, False
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        try:
            env = dict(os.environ, HERDR_CN_TEST_CONNECT_PORT=str(proxy.server_address[1]))
            result = subprocess.run([
                "cargo", "test", "--locked", "--manifest-path", "crates/herdr-cn-update/Cargo.toml",
                "--lib", "strict_public_update_get", "--", "--ignored", "--nocapture",
            ], capture_output=True, env=env, timeout=420)
        finally:
            proxy.shutdown()
    print("WinHTTP test exit", result.returncode, "CONNECT count", len(proxy.hosts))
    if result.returncode != 0:
        # Preserve stage and numeric failures only, never URLs, headers or raw stderr.
        print("WinHTTP status", re.findall(r"Win32 \d+|0x[0-9A-Fa-f]{8}|HTTP \d{3}",
                                           result.stderr.decode("utf-8", "replace")))
    check(not proxy.failed, "Unexpected WinHTTP proxy request or retry")
    if reject is None:
        check(result.returncode == 0 and b"1 passed" in result.stdout,
              "WinHTTP signed update via CONNECT failed")
        print("Verified WinHTTP manifest and full archive through HTTP CONNECT")
    else:
        check(result.returncode != 0 and b"WinHTTP GET" in result.stderr and
              any(code in result.stderr for code in (b"12175", b"12045", b"trust 0x")),
              "WinHTTP did not reject the untrusted peer as expected")
        print("WinHTTP rejected the untrusted TLS peer through HTTP CONNECT")
    check(proxy.hosts == [host for host, *_ in STAGES[:reject]], "Unexpected WinHTTP route")


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("probe", type=Path)
    ap.add_argument("--live", action="store_true", help="Allow verified GitHub release downloads")
    ap.add_argument("--winhttp", action="store_true", help="Exercise Windows native recovery requests")
    args = ap.parse_args()
    if args.winhttp and (os.name != "nt" or not args.live):
        ap.error("--winhttp requires Windows and --live")
    probe = args.probe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="herdr-tls-") as tmp:
        folder = Path(tmp)
        peer = untrusted_peer(folder)
        exercise(probe, folder, peer, 1)
        if args.live:
            if args.winhttp:
                winhttp(peer, 1)
                winhttp(peer, None)
            check(subprocess.run([probe], capture_output=True, timeout=180).returncode == 0,
                  "Signed direct update failed")
            print("Verified manifest and archive directly")
            exercise(probe, folder, peer, None)
            for reject in range(2, len(STAGES) + 1):
                exercise(probe, folder, peer, reject)
