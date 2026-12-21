"""Measure startup and idle RSS for a release build with dbui-ui/startup-probe.

Run on a Mac with a logged-in desktop. The probe draws an unfocused window
and exits after 30.5 s. One new empty settings directory is used per run.
"""
import argparse
import math
import os
import selectors
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def sample(binary):
    with tempfile.TemporaryDirectory(prefix="amberbeak-startup-") as scratch:
        env = dict(os.environ, AMBERBEAK_CONFIG_DIR=scratch,
                   AMBERBEAK_STARTUP_PROBE="1")
        env.pop("AMBERBEAK_GRID_PROBE", None)
        before = time.perf_counter()
        with subprocess.Popen([binary], stderr=subprocess.PIPE, env=env, bufsize=0) as process:
            try:
                with selectors.DefaultSelector() as selector:
                    selector.register(process.stderr, selectors.EVENT_READ)
                    while selector.select(10):
                        line = process.stderr.readline()
                        if not line:
                            raise RuntimeError("probe closed before drawing")
                        if line.strip() == b"AMBERBEAK_FRAME_READY":
                            break
                    else:
                        raise RuntimeError("no frame, check the startup-probe feature")
                elapsed = (time.perf_counter() - before) * 1000
                time.sleep(30)
                rss = int(subprocess.check_output(
                    ["ps", "-o", "rss=", "-p", str(process.pid)]))
                if process.wait(timeout=10):
                    raise RuntimeError("probe did not exit cleanly")
                return elapsed, rss / 1024
            finally:
                if process.poll() is None:
                    process.terminate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--runs", type=int, default=20)
    args = parser.parse_args()
    if sys.platform != "darwin" or args.runs < 1:
        parser.error("requires macOS and at least one run")
    results = []
    for i in range(args.runs):
        ms, rss = sample(args.binary.resolve())
        print(f"{i+1} first_frame_ms={ms:.2f} rss_MiB={rss:.2f}", flush=True)
        results.append((ms, rss))
    for field, numbers in zip(("first_frame_ms", "rss_MiB"), zip(*results)):
        p95 = sorted(numbers)[math.ceil(len(numbers)*.95)-1]
        print(f"{field} median={statistics.median(numbers):.2f} p95={p95:.2f}")


if __name__ == "__main__":
    main()
