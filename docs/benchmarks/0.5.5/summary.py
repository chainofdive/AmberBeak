"""Validate the v0.5.5 benchmark files and write a JSON summary to stdout."""

import argparse
import csv
import json
import math
from pathlib import Path
from statistics import median


def stats(values):
    values = sorted(values)
    n = len(values)
    assert n and all(math.isfinite(v) for v in values)
    return {
        "n": n,
        "min": values[0],
        "median": median(values),
        "p95": values[math.ceil(0.95 * n) - 1],
        "max": values[-1],
    }


def lines(path):
    return path.read_text(encoding="utf-8").splitlines()


def memory(path):
    rows = list(csv.DictReader(lines(path)))
    assert len(rows) == 10
    results = {}
    for name in ("empty", "orders"):
        group = [r for r in rows if r["scenario"] == name]
        assert [int(r["run"]) for r in group] == list(range(1, 6))
        assert all(
            r["version"] == "0.5.5" and 30 <= float(r["elapsed_s"]) <= 30.5
            for r in group
        )
        for metric in ("phys_footprint", "rss"):
            results[f"{name}.{metric}_MiB"] = stats(
                int(r[metric + "_bytes"]) / 2**20 for r in group
            )
    return results


def tabs(path):
    runs = [json.loads(line) for line in lines(path)]
    assert [r["run"] for r in runs] == list(range(1, 6))
    for r in runs:
        assert [m["tabs"] for m in r["memory"]] == [1, 5, 10]
        assert len(r["switch_ms"]) == 100
    delays = [delay for r in runs for delay in r["switch_ms"]]
    results = {"switch_ms": stats(delays)}
    assert results["switch_ms"]["min"] >= 0
    for threshold in (50, 100):
        results["switch_ms"][f"over_{threshold}_ms"] = sum(
            d > threshold for d in delays
        )
    for i, count in enumerate((1, 5, 10)):
        for metric in ("phys_footprint", "rss"):
            results[f"{count}tabs.{metric}_MiB"] = stats(
                r["memory"][i][metric + "_bytes"] / 2**20 for r in runs
            )
    # Pair the two readings within each process before taking the median.
    results["10minus1.phys_footprint_MiB"] = stats(
        (
            r["memory"][2]["phys_footprint_bytes"]
            - r["memory"][0]["phys_footprint_bytes"]
        )
        / 2**20
        for r in runs
    )
    return results


def fields(words):
    return {k: float(v) for k, v in (word.split("=") for word in words)}


def check_runs(rows, metrics, tolerance):
    """Individual samples have fewer decimal places than some aggregate lines."""
    assert len(rows) == 20 + len(metrics)
    samples = []
    for i, row in enumerate(rows[:20], 1):
        index, *parts = row.split()
        assert int(index) == i
        samples.append(fields(parts))
    results = {}
    for name, row in zip(metrics, rows[20:]):
        metric, *parts = row.split()
        assert metric == name
        values = stats(s[name] for s in samples)
        assert values["min"] >= 0
        reported = fields(parts)
        assert {"median", "p95"} <= reported.keys() <= {"median", "p95", "max"}
        for key, value in reported.items():
            assert abs(value - values[key]) < tolerance
        values.update(reported)
        results[name] = values
    return results


def export(path):
    rows = lines(path)
    assert len(rows) == 46
    return {
        size: check_runs(
            [line.split(" ", 1)[1] for line in rows if line.startswith(size + " ")],
            ("seconds", "increase_MiB", "peak_MiB"),
            0.001,
        )
        for size in ("100000", "1000000")
    }


def grid(path):
    # The original probe prints only aggregates. Check their shape and order.
    rows = lines(path)
    assert len(rows) == 8
    result = {}
    for i, db in enumerate(("pg", "mysql")):
        start = 4 * i
        assert rows[start] == f"Running {db}"
        assert rows[start + 3] == "AMBERBEAK_GRID_DONE"
        for j, (metric, n) in enumerate((("page_ms", 20), ("frame_ms", 220)), 1):
            name, *parts = rows[start + j].split()
            values = fields(parts)
            assert name == metric and values["n"] == n
            assert 0 < values["median"] <= values["p95"] <= values["max"]
            result[f"{db}.{metric}"] = values
    return result


def cpu(path):
    idle = {}
    for row in csv.DictReader(lines(path)):
        group = idle.setdefault(row["stage"], [])
        assert int(row["interval"]) == len(group) + 1
        v = int(row["idle_pct"])
        assert 0 <= v <= 100
        group.append(v)
    return {name: stats(values) for name, values in idle.items()}


def main():
    if not __debug__:
        raise SystemExit("Run without -O to keep validation enabled.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "path", type=Path, nargs="?", default=Path(__file__).with_name("data")
    )
    folder = parser.parse_args().path
    summary = {
        "memory": memory(folder / "memory.csv"),
        "startup": check_runs(
            lines(folder / "startup.txt"), ("first_frame_ms", "rss_MiB"), 0.011
        ),
    }
    for name, suffix, read in (
        ("tabs", "jsonl", tabs),
        ("grid", "txt", grid),
        ("export", "txt", export),
    ):
        for index in (1, 2):
            tag = f"{name}-{index}"
            summary[tag] = read(folder / f"{tag}.{suffix}")
    if (folder / "cpu-idle.csv").exists():
        summary["cpu_idle_pct"] = cpu(folder / "cpu-idle.csv")
        assert set(summary["cpu_idle_pct"]) == set(summary) - {"cpu_idle_pct"}
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
