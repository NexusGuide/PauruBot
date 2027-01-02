"""Loopback HTTPS panel for native integration tests. No production credentials."""

import json
import ssl
import threading
from contextlib import contextmanager
from datetime import UTC, datetime, timedelta
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from ipaddress import ip_address
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import parse_qs, urlsplit

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec


@contextmanager
def local_panel():
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def reply(self, body):
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(json.dumps(body).encode())))
            self.end_headers()
            self.wfile.write(json.dumps(body).encode())

        def do_POST(self):
            if self.path == "/login":
                self.send_response(200)
                self.send_header("Set-Cookie", "session=local; Secure; HttpOnly")
                self.send_header("Content-Length", "16")
                self.end_headers()
                self.wfile.write(b'{"success":true}')
                return
            if self.path.endswith("/clientIps/sample"):
                if self.headers.get("Cookie") != "session=local":
                    return self.send_error(403)
                return self.reply(
                    {"success": True, "obj": ["192.0.2.1 (now)", {"ip": "2001:db8::1"}, "192.0.2.1", "bad"]}
                )
            if self.path == "/api/user/by-username/sample/revoke_sub":
                if self.headers.get("Authorization") != "Bearer sample":
                    return self.send_error(403)
                return self.reply(
                    {
                        "username": "sample",
                        "data_limit": 2048,
                        "used_traffic": 187,
                        "subscription_url": "/sub/rotated",
                        "expire": 2000000000,
                    }
                )
            data = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
            if self.path != "/api/admin/token" or data.get("password") != ["local-only"]:
                return self.send_error(403)
            self.reply({"access_token": "sample"})

        def do_GET(self):
            if self.path == "/sub/rotated":
                import base64

                assert self.headers.get("Authorization") is None
                data = base64.b64encode(
                    b"vless://test@localhost:443\nvless://test@example.invalid:443\ntg://socks?server=example.invalid&port=1080"
                )
                self.send_response(200)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            if self.headers.get("Authorization") != "Bearer sample":
                return self.send_error(401)
            url = urlsplit(self.path)
            if url.path == "/api/users":
                offset = parse_qs(url.query)["offset"]
                if offset == ["0"]:
                    users = [
                        {"username": "aa", "admin": "alice"},
                        {"username": "bb", "admin": {"username": "alice"}},
                    ]
                elif offset == ["2"]:
                    users = [{"username": "aa", "admin": "alice"}, {"username": "cc", "admin": "bob"}]
                else:
                    return self.send_error(400)
                return self.reply({"total": 4, "users": users})
            replies = {
                "/api/core/access/insights": {
                    "items": [
                        {"user_label": "sample", "sources": ["192.0.2.1", "2001:db8::1"]},
                        {"user_key": "unrelated", "sources": ["192.0.3.1"]},
                    ]
                },
                "/api/system": {
                    "version": "local",
                    "total_user": "4",
                    "cpu_usage": 105,
                    "ram_used": 555,
                    "secret": "omit",
                },
                "/api/nodes": {"nodes": [{"id": 7, "name": "East", "status": "online", "secret": "omit"}]},
                "/api/nodes/realtime_stats": {"7": {"cpu_percent": 12.5, "memory_total": "2048"}},
                "/api/admin": {
                    "username": "operator",
                    "total_users": 4,
                    "role": {"name": "limited", "limits": {"max_users": 20}},
                    "password": "omit",
                },
                "/api/admins": {"admins": [{"username": "alice"}, {"username": "unused"}]},
                "/api/groups": {"groups": [{"id": 7, "name": "East", "secret": "omit"}]},
                "/api/inbounds": {"vless": [{"tag": "east", "secret": "omit"}]},
                "/api/user/by-username/sample": {
                    "username": "sample",
                    "used_traffic": 187,
                    "data_limit": 2048,
                    "expire": 2000000000,
                    "online_at": "2025-01-02T03:04:05Z",
                    "id": 9,
                    "subscription_url": "/sub/test",
                },
                "/api/user/by-username/alice": {
                    "username": "alice",
                    "used_traffic": "128",
                    "data_limit": 512,
                    "expire": 1700000000000,
                    "subscription_url": "private",
                },
                "/api/user/by-username/bob": {"username": "bob", "expire": "2025-01-02T03:04:05Z"},
            }
            if url.path not in replies:
                return self.send_error(403)
            self.reply(replies[url.path])

    key = ec.generate_private_key(ec.SECP256R1())
    name = x509.Name([x509.NameAttribute(x509.NameOID.COMMON_NAME, "localhost")])
    now = datetime.now(UTC)
    cert = (
        x509.CertificateBuilder()
        .subject_name(name)
        .issuer_name(name)
        .public_key(key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - timedelta(minutes=1))
        .not_valid_after(now + timedelta(hours=1))
        .add_extension(x509.SubjectAlternativeName([x509.IPAddress(ip_address("127.0.0.1"))]), critical=False)
        .sign(key, hashes.SHA256())
        .public_bytes(serialization.Encoding.PEM)
    )
    with TemporaryDirectory() as temp, ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        file = Path(temp) / "local.pem"
        file.write_bytes(
            cert
            + key.private_bytes(
                serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()
            )
        )
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(file)
        server.socket = ctx.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield {
                "base_url": f"https://127.0.0.1:{server.server_port}",
                "tls_cert_pem": cert.decode(),
                "allow_private_address": True,
            }
        finally:
            server.shutdown()
            thread.join()
