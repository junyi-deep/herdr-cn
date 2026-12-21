"""Exercise the real Rust update probe through an isolated HTTP CONNECT proxy.

Build with cargo build --locked --manifest-path crates/herdr-cn-update/Cargo.toml --example probe
then run python3 scripts/check-update-tls.py PATH_TO_PROBE [--live].
The default checks only a local untrusted TLS peer. --live also downloads the
public signed release twice and fails each individual TLS hop in turn.
The probe uses reqwest with native TLS and its normal system trust settings.
Requires Python 3.11+ and OpenSSL 3+. Never installs certificates or uses a
real profile. Only public host names and test stages are printed.
"""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import select
import socket
import socketserver
import ssl
import subprocess
import tempfile
import threading

API = "api.github.com"
GITHUB = "github.com"
CDNS = ("release-assets.githubusercontent.com", "objects.githubusercontent.com")
HOSTS = (API, GITHUB, *CDNS)
DISCOVERY = (API, "Release discovery", "Initial request")
RESOURCES = ("Manifest", "Checksums", "Checksum signature", "Update archive")


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def stages(hosts):
    # Each browser_download_url is either served by github.com or redirected
    # once to a release CDN. Learn optional hops from a verified transfer.
    check(hosts and hosts[0] == API, "Missing release discovery")
    result = [DISCOVERY]
    for resource in RESOURCES:
        index = len(result)
        check(index < len(hosts) and hosts[index] == GITHUB, f"Missing {resource} request")
        result.append((GITHUB, resource, "Initial request"))
        if len(result) < len(hosts) and hosts[len(result)] in CDNS:
            result.append((hosts[len(result)], resource, "Redirect 1"))
    check(len(hosts) == len(result), "Unexpected CONNECT after the archive")
    return result


def untrusted_peer(folder):
    cert, key = folder / "test.pem", folder / "key.pem"
    subprocess.run([
        "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-subj", "/CN=herdr.invalid", "-addext", "basicConstraints=critical,CA:FALSE",
        "-addext", "subjectAltName=" + ",".join(f"DNS:{host}" for host in HOSTS),
        "-keyout", key, "-out", cert,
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
        check(method == b"CONNECT" and host in HOSTS and port == "443", "Unexpected target")
        server = self.server
        server.hosts.append(host)
        client.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        if len(server.hosts) == server.reject:
            try:
                with server.peer.wrap_socket(client, server_side=True) as tls:
                    check(not tls.recv(1), "Request sent to an untrusted server")
            except (ssl.SSLError, ConnectionResetError, ConnectionAbortedError):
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
                except (ConnectionResetError, ConnectionAbortedError, BrokenPipeError):
                    # A client can close a redirect without reading its body.
                    # The route and verified bytes are checked below.
                    return


class Proxy(socketserver.ThreadingTCPServer):
    def handle_error(self, request, client_address):
        self.failed = True  # Do not dump exceptions with connection details.


def exercise(probe, folder, peer, expected=None, *, system=False):
    reject = len(expected) if expected else None
    with Proxy(("127.0.0.1", 0), Tunnel) as proxy:
        proxy.hosts, proxy.peer, proxy.reject, proxy.failed = [], peer, reject, False
        address = f"http://127.0.0.1:{proxy.server_address[1]}"
        config = {"mode": "system"} if system else {"mode": "http", "address": address}
        (folder / "update-network.json").write_text(json.dumps(config), encoding="utf-8")
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        try:
            # Only the system mode may use the proxy from the environment.
            credentials = "unused-proxy-user:unused-proxy-key"
            bogus = f"http://{credentials}@127.0.0.1:1"
            endpoint, bypass = (address, "") if system else (bogus, "*")
            env = dict(os.environ, NO_PROXY=bypass, no_proxy=bypass, HTTPS_PROXY=endpoint, https_proxy=endpoint)
            p = subprocess.run([probe, "--profile", folder], env=env, capture_output=True, timeout=180)
        finally:
            proxy.shutdown()
    check(not proxy.failed, "Proxy failure or unexpected retry")
    check(not list(folder.glob(".update-probe-*")), "Unremoved download files")
    output = (p.stdout + p.stderr).decode("utf-8", "replace")
    forbidden = (*credentials.split(":"), base64.b64encode(credentials.encode()).decode(),
                 "127.0.0.1", "://", "?", "Authorization:", str(folder))
    check(not any(x in output for x in forbidden), "Unredacted diagnostic")
    if reject is None:
        check(p.returncode == 0 and b"signed checksums" in p.stdout and b"verified" in p.stdout,
              "Signed update via proxy failed")
        route = stages(proxy.hosts)
        print("Verified release API, manifest, signed checksums and archive through HTTP CONNECT",
              proxy.hosts)
        return route
    check(proxy.hosts == [host for host, *_ in expected], "Unexpected proxy route")
    host, resource, phase = expected[-1]
    err = p.stderr.decode("utf-8", "replace")
    check(p.returncode != 0 and re.search(r"(?<![\w.-])" + re.escape(host) + r"(?![\w.-])", err)
          and all(x in err for x in (resource, phase, "TLS")),
          "Untrusted certificate failure missing or misclassified")
    mode = "system" if system else "manual"
    print(f"Rejected untrusted TLS peer · {mode} · {resource} · {phase} · {host}")


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("probe", type=Path)
    ap.add_argument("--live", action="store_true", help="Allow verified GitHub release downloads")
    args = ap.parse_args()
    probe = args.probe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="herdr-tls-") as tmp:
        folder = Path(tmp)
        peer = untrusted_peer(folder)
        exercise(probe, folder, peer, [DISCOVERY])
        exercise(probe, folder, peer, [DISCOVERY], system=True)
        if args.live:
            bogus = "http://127.0.0.1:1"
            env = dict(os.environ, NO_PROXY="", no_proxy="", HTTPS_PROXY=bogus, https_proxy=bogus)
            check(subprocess.run([probe], env=env, capture_output=True, timeout=180).returncode == 0,
                  "Signed direct update failed")
            print("Verified release API, manifest, signed checksums and archive directly")
            route = exercise(probe, folder, peer)
            for reject in range(2, len(route) + 1):
                exercise(probe, folder, peer, route[:reject])
