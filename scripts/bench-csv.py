"""Measure the release CSV path against the local Compose Postgres service.

The test writes, checks and deletes a temporary CSV on every run. RSS covers
the export process only. Run on macOS from a checkout with native build tools.
"""
import argparse
import ctypes
import json
import math
import os
import statistics
import subprocess
import sys
import threading
from pathlib import Path


def build():
    artifacts = subprocess.check_output(
        ["cargo", "test", "--locked", "--release", "-p", "dbui-ui",
         "--lib", "--no-run", "--message-format=json-render-diagnostics"],
        cwd=Path(__file__).resolve().parents[1], text=True)
    for message in map(json.loads, artifacts.splitlines()):
        if (message.get("executable") and message["target"]["name"] == "dbui_ui"
                and message["profile"]["test"]):
            return message["executable"]
    raise RuntimeError("could not find the release test executable")


def measure(libproc, binary, rows):
    def rss():
        # Darwin PROC_PIDTASKINFO. The second u64 is pti_resident_size.
        info = (ctypes.c_uint64 * 12)()
        size = libproc.proc_pidinfo(process.pid, 4, 0, ctypes.byref(info),
                                   ctypes.sizeof(info))
        if size >= 16:
            return info[1] / 2**20
        return 0.0

    done = threading.Event()
    samples = []

    def collect():
        while not done.wait(.01):
            samples.append(rss())

    with subprocess.Popen(
        [binary, "--ignored", "--nocapture", "measure_streamed_csv"],
        env=dict(os.environ, AMBERBEAK_CSV_ROWS=str(rows)),
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
    ) as process:
        start = 0
        seconds = None
        sampler = threading.Thread(target=collect)
        log = []
        try:
            for line in process.stdout:
                log.append(line)
                if "CSV_CONNECTED" in line:
                    start = rss()
                    samples.append(start)
                    sampler.start()
                if "CSV_DONE" in line:
                    samples.append(rss())
                    done.set()
                    seconds = float(line.split("seconds=")[1])
            if process.wait() or not start or seconds is None:
                raise RuntimeError("".join(log))
        finally:
            done.set()
            if sampler.is_alive():
                sampler.join()
    peak = max(samples)
    return seconds, peak - start, peak


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=20)
    args = parser.parse_args()
    if sys.platform != "darwin" or args.runs < 1:
        parser.error("requires macOS and at least one run")
    libproc = ctypes.CDLL("/usr/lib/libproc.dylib")
    binary = build()
    names = ["seconds", "increase_MiB", "peak_MiB"]
    for rows in (100_000, 1_000_000):
        results = []
        for index in range(args.runs):
            sample = measure(libproc, binary, rows)
            results.append(sample)
            print(rows, index + 1, *(f"{k}={v:.3f}" for k, v in zip(names, sample)),
                  flush=True)
        for field, values in zip(names, zip(*results)):
            p95 = sorted(values)[math.ceil(.95 * len(values)) - 1]
            print(rows, field, f"median={statistics.median(values):.4f}",
                  f"p95={p95:.4f} max={max(values):.4f}", flush=True)


if __name__ == "__main__":
    main()
