#!/usr/bin/env python3
"""Run the MongoDB driver and GPUI tests against a TLS-only disposable server."""
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
SEED = ROOT / "crates/dbui-driver/tests/fixtures/mongodb.js"


def check(*args, **kwargs):
    return subprocess.run(args, cwd=ROOT, text=True, check=True, **kwargs)


def certificate(work):
    certs = work / "server"
    certs.mkdir()
    # The CA private key stays outside the mount. The operating system trust
    # store is never changed. The test must refuse 127.0.0.1 as a hostname.
    check("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
          "-subj", "/CN=AmberBeak test CA", "-keyout", work / "ca.key",
          "-out", certs / "ca.crt", "-addext", "basicConstraints=critical,CA:TRUE",
          stderr=subprocess.DEVNULL)
    check("openssl", "req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost",
          "-keyout", work / "server.key", "-out", work / "server.csr", stderr=subprocess.DEVNULL)
    (work / "ext").write_text("subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\n"
                              "extendedKeyUsage=serverAuth\n")
    check("openssl", "x509", "-req", "-in", work / "server.csr", "-CA", certs / "ca.crt",
          "-CAkey", work / "ca.key", "-CAcreateserial", "-days", "1", "-extfile", work / "ext",
          "-out", work / "server.crt")
    (certs / "server.pem").write_bytes((work / "server.crt").read_bytes()
                                       + (work / "server.key").read_bytes())
    return certs


def main():
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="amber-mongo-") as scratch:
        certs = certificate(Path(scratch))
        env = dict(os.environ, MONGO_INITDB_ROOT_PASSWORD=secrets.token_hex(24),
                   AMBER_TEST_MONGO_PASSWORD=secrets.token_hex(24))
        cid = check("docker", "run", "--rm", "-d", "-p", "127.0.0.1::27017",
                    "--user", f"{os.getuid()}:{os.getgid()}", "--env", "HOME=/tmp",
                    "--mount", f"type=bind,src={certs},dst=/tls,readonly",
                    "--entrypoint", "sh", "mongo:8.0", "-ec",
                    "mkdir /tmp/amber && exec mongod --dbpath /tmp/amber --bind_ip_all "
                    "--auth --tlsMode requireTLS --tlsCertificateKeyFile /tls/server.pem "
                    "--tlsCAFile /tls/ca.crt --tlsAllowConnectionsWithoutCertificates",
                    capture_output=True).stdout.strip()
        try:
            shell = ["docker", "exec", "-i", "-e", "MONGO_INITDB_ROOT_PASSWORD",
                     "-e", "AMBER_TEST_MONGO_PASSWORD", cid, "mongosh", "--quiet",
                     "--host", "localhost", "--tls", "--tlsCAFile", "/tls/ca.crt"]
            for _ in range(40):
                if subprocess.run([*shell, "--eval", "db.runCommand({ping:1})"], env=env,
                                  capture_output=True, timeout=40).returncode == 0:
                    break
                time.sleep(1)
            else:
                raise RuntimeError("MongoDB did not become ready")
            check(*shell, "--eval",
                  'db.getSiblingDB("admin").createUser({user:"amber_admin",'
                  'pwd:process.env.MONGO_INITDB_ROOT_PASSWORD,roles:["root"]})', env=env)
            check(*shell, "--eval", SEED.read_text(encoding="utf-8"), env=env)
            address = check("docker", "port", cid, "27017/tcp", capture_output=True).stdout.strip()
            host, port = address.rsplit(":", 1)
            if host != "127.0.0.1" or not 0 < int(port) < 65536:
                raise RuntimeError("Expected a loopback-only port")
            del env["MONGO_INITDB_ROOT_PASSWORD"]
            env.update(AMBER_TEST_MONGO_PORT=port, AMBER_TEST_MONGO_CA=str(certs / "ca.crt"))
            check("cargo", "test", "--workspace", "--locked", "--test", "mongodb",
                  "--", "--ignored", env=env)
            check("cargo", "test", "--workspace", "--locked", "--lib", "mongodb_profile_browses",
                  "--", "--test-threads=1", env=env)
        finally:
            check("docker", "stop", "--time", "20", cid, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    main()
