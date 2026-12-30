#!/usr/bin/env python3
"""Exercise writes and conflict handling in a disposable loopback-only MariaDB."""
import argparse
import os
from pathlib import Path
import secrets
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent


def check(*args, **kwargs):
    return subprocess.run(args, cwd=ROOT, text=True, check=True, **kwargs)


def exercise(version):
    print(f"Testing MariaDB {version}", flush=True)
    env = dict(os.environ, MARIADB_ROOT_PASSWORD=secrets.token_hex(24),
               MARIADB_PASSWORD=secrets.token_hex(24))
    cid = check("docker", "run", "--rm", "-d", "-p", "127.0.0.1::3306",
                "--label", "com.amberbeak.validation=mariadb",
                "-e", "MARIADB_ROOT_PASSWORD", "-e", "MARIADB_PASSWORD",
                "-e", "MARIADB_DATABASE=amber_workflows", "-e", "MARIADB_USER=amber_test",
                f"mariadb:{version}", env=env, stdout=subprocess.PIPE).stdout.strip()
    try:
        del env["MARIADB_ROOT_PASSWORD"]
        address = check("docker", "port", cid, "3306/tcp", capture_output=True).stdout.strip()
        host, port = address.rsplit(":", 1)
        if host != "127.0.0.1" or not 0 < int(port) < 65536:
            raise RuntimeError("Expected a loopback-only port")
        ping = ["docker", "exec", "-e", "MYSQL_PWD", cid, "mariadb",
                "--host=127.0.0.1", "--user=amber_test", "--database=amber_workflows",
                "--execute=SELECT 1"]
        for _ in range(90):
            if subprocess.run(ping, env=dict(env, MYSQL_PWD=env["MARIADB_PASSWORD"]),
                              capture_output=True, timeout=20).returncode == 0:
                break
            time.sleep(1)
        else:
            raise RuntimeError("MariaDB did not become ready")
        env["AMBER_TEST_MARIA_PORT"] = port
        check("cargo", "test", "--locked", "--workspace", "--test", "mariadb",
              "--", "--ignored", env=env)
        check("cargo", "test", "--locked", "--workspace", "--lib",
              "an_edit_under_a_filter_commits_against_mariadb", "--", "--test-threads=1", env=env)
    finally:
        check("docker", "stop", "--time", "20", cid, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", choices=["10.11", "11.4"])
    args = parser.parse_args()
    for release in ([args.version] if args.version else ["10.11", "11.4"]):
        exercise(release)
