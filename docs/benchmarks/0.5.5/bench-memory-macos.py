#!/usr/bin/env python3
"""Sample the macOS app or measure loaded tabs with a startup-probe binary.

Run from a logged-in desktop. Each launch opens a foreground window. Leave it
alone until the run finishes. The script only terminates its own subprocesses.
"""

import argparse
import csv
import ctypes
import json
import os
import plistlib
import selectors
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SAMPLE = Path(__file__).resolve().parents[1] / "docs/sample/lagoon.sqlite"


class Usage(ctypes.Structure):
    """Darwin sys/resource.h, struct rusage_info_v0."""

    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [
        (name, ctypes.c_uint64)
        for name in (
            "user_time",
            "system_time",
            "pkg_idle_wkups",
            "interrupt_wkups",
            "pageins",
            "wired_size",
            "resident_size",
            "phys_footprint",
            "proc_start_abstime",
            "proc_exit_abstime",
        )
    ]


def memory(lib, pid):
    usage = Usage()
    if lib.proc_pid_rusage(pid, 0, ctypes.byref(usage)):
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))
    if not usage.phys_footprint or not usage.resident_size:
        raise RuntimeError("No process memory sample")
    return usage.phys_footprint, usage.resident_size


def prepare(profile):
    database = profile / "lagoon.sqlite"
    shutil.copyfile(SAMPLE, database)
    with sqlite3.connect(database.as_uri() + "?mode=ro", uri=True) as conn:
        if conn.execute("SELECT count(*) FROM orders").fetchone() != (720,):
            raise ValueError("Unexpected orders fixture")
    conn.close()
    connection = {
        "id": 1,
        "name": "Lagoon Coffee",
        "driver": "sqlite",
        "host": "",
        "port": 0,
        "username": "",
        "database": str(database),
        "read_only": True,
        "environment": "development",
    }
    table = {"kind": "table", "schema": "main", "name": "orders"}
    tab = {"connection": 1, "tabs": [table], "active_tab": 0, "expanded": ["main"]}
    (profile / "connections.json").write_text(json.dumps([connection]))
    (profile / "session.json").write_text(json.dumps({"tabs": [tab], "active": 0}))
    return database


def sample(binary, lib, scenario, seconds):
    with tempfile.TemporaryDirectory(prefix="amberbeak-memory-") as directory:
        profile = Path(directory).resolve()
        database = prepare(profile) if scenario == "orders" else None
        env = dict(os.environ, AMBERBEAK_CONFIG_DIR=str(profile))
        for key in ("AMBERBEAK_STARTUP_PROBE", "AMBERBEAK_GRID_PROBE"):
            env.pop(key, None)
        # NSArgumentDomain overrides Sparkle's setting for this launch only.
        command = [binary, "-SUEnableAutomaticChecks", "NO"]
        start = time.monotonic()
        with subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL) as child:
            try:
                time.sleep(max(0, seconds - (time.monotonic() - start)))
                if child.poll() is not None:
                    raise RuntimeError("Test process exited before the sample")
                footprint, rss = memory(lib, child.pid)
                elapsed = time.monotonic() - start
                if elapsed > seconds + 0.5:
                    raise RuntimeError("Missed sample time, keep the Mac awake")
                if database:
                    # Verify after sampling, so lsof does not affect the result.
                    subprocess.run(
                        [
                            "/usr/sbin/lsof",
                            "-nP",
                            "-a",
                            "-p",
                            str(child.pid),
                            str(database),
                        ],
                        check=True,
                        stdout=subprocess.DEVNULL,
                    )
                return round(elapsed, 4), footprint, rss
            finally:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.kill()


def tabs_sample(binary, lib):
    """Collect memory at three verified page counts and 100 callback intervals."""
    with tempfile.TemporaryDirectory(prefix="amberbeak-tabs-") as folder:
        profile = Path(folder).resolve()
        conn = sqlite3.connect(profile / "tabs.sqlite")
        try:
            columns = ", ".join(f"c{i} TEXT" for i in range(1, 20))
            fields = ", ".join(["'주문'"] + ["'abcdefghijkl'"] * 18)
            for n in range(1, 11):
                conn.execute(
                    f"CREATE TABLE grid_{n}(id INTEGER PRIMARY KEY, {columns})"
                )
                conn.execute(f"""INSERT INTO grid_{n}
                    WITH RECURSIVE ids(i) AS (
                        VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<10000
                    ) SELECT i, {fields} FROM ids""")
            conn.commit()
        finally:
            conn.close()
        env = dict(
            os.environ,
            AMBERBEAK_CONFIG_DIR=str(profile),
            AMBERBEAK_STARTUP_PROBE="1",
            AMBERBEAK_GRID_PROBE="sqlite-tabs",
        )
        with subprocess.Popen(
            [binary],
            env=env,
            stderr=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            bufsize=0,
        ) as child:
            readings = []
            try:
                with selectors.DefaultSelector() as sel:
                    sel.register(child.stderr, selectors.EVENT_READ)
                    while sel.select(65):
                        line = child.stderr.readline()
                        if not line:
                            raise RuntimeError("Probe stopped before all switches")
                        if line.startswith(b"AMBERBEAK_LOADED "):
                            count = int(line.split()[1])
                            if count != (1, 5, 10)[len(readings)]:
                                raise RuntimeError("Unexpected checkpoint")
                            time.sleep(0.5)
                            footprint, rss = memory(lib, child.pid)
                            readings.append(
                                {
                                    "tabs": count,
                                    "phys_footprint_bytes": footprint,
                                    "rss_bytes": rss,
                                }
                            )
                            (profile / f"sampled-{count}").touch()
                        elif line.startswith(b"AMBERBEAK_SWITCH_MS "):
                            switches = json.loads(line.split(maxsplit=1)[1])
                            if (
                                len(readings) != 3
                                or len(switches) != 100
                                or child.wait(timeout=5)
                            ):
                                raise RuntimeError("Incomplete tab probe")
                            return {"memory": readings, "switch_ms": switches}
                        elif line.strip() != b"AMBERBEAK_FRAME_READY":
                            print(
                                line.decode(errors="replace").strip(), file=sys.stderr
                            )
                    raise RuntimeError(
                        "Probe stalled. Check --features dbui-ui/startup-probe"
                    )
            finally:
                if child.poll() is None:
                    child.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "path", type=Path, help="AmberBeak.app or the --tabs probe executable"
    )
    parser.add_argument(
        "--tabs", action="store_true", help="measure loaded tabs and emit JSONL"
    )
    parser.add_argument("--runs", type=int, default=5, help="runs per scenario")
    parser.add_argument("--seconds", type=int, default=30)
    args = parser.parse_args()
    if sys.platform != "darwin" or args.runs < 1 or args.seconds < 1:
        parser.error("requires macOS, positive runs and positive seconds")
    lib = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    lib.proc_pid_rusage.argtypes = (ctypes.c_int, ctypes.c_int, ctypes.c_void_p)
    lib.proc_pid_rusage.restype = ctypes.c_int
    app = args.path.expanduser().resolve()
    if args.tabs:
        if not app.is_file():
            parser.error("--tabs requires a startup-probe executable")
        for run in range(1, args.runs + 1):
            print(json.dumps(dict(run=run, **tabs_sample(app, lib))), flush=True)
        return
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    if info["CFBundleIdentifier"] != "com.chainofdive.amberbeak":
        parser.error("expected the AmberBeak app")
    binary = app / "Contents/MacOS/AmberBeak"
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        ["version", "run", "scenario", "elapsed_s", "phys_footprint_bytes", "rss_bytes"]
    )
    for run in range(1, args.runs + 1):
        for scenario in ("empty", "orders"):
            result = sample(binary, lib, scenario, args.seconds)
            writer.writerow(
                [info["CFBundleShortVersionString"], run, scenario, *result]
            )
            sys.stdout.flush()


if __name__ == "__main__":
    main()
