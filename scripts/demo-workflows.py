#!/usr/bin/env python3
"""Start the local Mac build with isolated copies of Lagoon Coffee."""
import argparse
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess

ROOT = Path(__file__).resolve().parent.parent
BASE = ROOT / "build" / "previews" / "workflows"
PROFILE = BASE / "lagoon"
ENV = dict(os.environ, AMBERBEAK_CONFIG_DIR=str(PROFILE))
QUERY = """SELECT id, name_ko, stock + 0 AS stock
FROM products
ORDER BY id;
"""
JOIN = """SELECT o.id, c.nickname, o.status
FROM orders o
JOIN customers c ON """


def add_delivery_example():
    # Older demo profiles keep their data, tabs and edits on upgrade.
    path = PROFILE / "delivery.json"
    try:
        with path.open("x", encoding="utf-8") as output:
            json.dump([{"sku": "003", "receipt": {"qty": 12, "store": "성수점"}}],
                      output, ensure_ascii=False, indent=2)
            output.write("\n")
    except FileExistsError:
        pass


def setup(cli):
    marker = PROFILE / "lagoon-demo-v1"
    if PROFILE.exists():
        if PROFILE.is_symlink() or not marker.is_file():
            raise SystemExit(f"Choose an unused demo directory. Existing files kept in {PROFILE}")
        add_delivery_example()
        return
    PROFILE.mkdir(parents=True, mode=0o700)
    profiles = []
    for label, tag, stock in [("Lagoon Dev", "development", 18), ("Lagoon Stage", "staging", 30)]:
        db = PROFILE / f"{tag}.sqlite"
        shutil.copyfile(ROOT / "docs" / "sample" / "lagoon.sqlite", db)
        conn = sqlite3.connect(db)
        try:
            with conn:
                conn.execute("UPDATE products SET stock=? WHERE id=3", (stock,))
            assert conn.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            assert conn.execute(QUERY).fetchall()[2] == (3, "제주 말차", stock)
            assert conn.execute(JOIN + "o.customer_id=c.id").fetchone()
        finally:
            conn.close()
        profiles.append(dict(name=label, driver="sqlite", database=str(db),
                             environment=tag, read_only=True))

    project = PROFILE / "demo.yaml"
    project.write_text(json.dumps(dict(version=1, connections=profiles)), encoding="utf-8")
    subprocess.run([cli, "init", "--file", project, "--apply", "--json"], env=ENV,
                   check=True, stdout=subprocess.DEVNULL)
    connections = json.loads((PROFILE / "connections.json").read_text(encoding="utf-8"))
    by_name = {c["name"]: c["id"] for c in connections if c["read_only"]}
    session = {"tabs": [], "active": 0}
    for profile in profiles:
        session["tabs"].append({
            "connection": by_name[profile["name"]],
            "expanded": ["main"],
            "tabs": [
                {"kind": "table", "schema": "main", "name": "products"},
                {"kind": "sql", "text": QUERY},
                {"kind": "sql", "text": JOIN},
            ],
        })
    (PROFILE / "session.json").write_text(json.dumps(session), encoding="utf-8")
    (PROFILE / "inventory.csv").write_text(
        "sku,name,stock\n001,라군 라테,42\n002,콜드 브루,36\n003,제주 말차,18\n",
        encoding="utf-8")
    (PROFILE / "incoming.tsv").write_text("sku\tqty\n001\t3\n003\t12\n", encoding="utf-8")
    add_delivery_example()
    marker.touch()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=BASE / "AmberBeak.app")
    parser.add_argument("--prepare-only", action="store_true")
    args = parser.parse_args()
    os.umask(0o077)
    contents = args.app.resolve() / "Contents"
    desktop = contents / "MacOS" / "AmberBeak"
    cli = contents / "Helpers" / "amberbeak"
    if not all(os.access(path, os.X_OK) for path in (desktop, cli)):
        raise SystemExit("Build the Mac preview with make bundle APP=build/previews/workflows/AmberBeak.app")
    setup(cli)
    print(f"Demo data and settings · {PROFILE}", flush=True)
    if not args.prepare_only:
        os.execve(desktop, [str(desktop)], ENV)


if __name__ == "__main__":
    main()
