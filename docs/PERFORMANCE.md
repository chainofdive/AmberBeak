# AmberBeak 0.5.5 performance on macOS

[한국어](PERFORMANCE.ko.md) · [Project overview](../README.md) · [Download 0.5.5](https://github.com/chainofdive/AmberBeak/releases/tag/v0.5.5) · [Measurements](benchmarks/0.5.5/data/) · [Reproduce the tests](benchmarks/0.5.5/)

**The signed app had a median physical footprint of 68.3 MiB with a SQLite orders table open.** In a separate instrumented build, ten tabs holding 100,000 cells in total used about 100 MiB in both passes.

Switching between loaded tabs took about 10 ms at the median in both passes. With almost no spare CPU capacity in the second pass, 25 of 500 switches took longer than 50 ms.

We measured one development Mac on December 30, 2026. It had an 8-core Apple M1 Pro, 16 GB of memory, macOS 26.5.2, a 100 Hz display and a 1200 × 780 pt window. Background work included other builds and an emulator. The workload varied between passes, so these observations cannot isolate the effect of CPU load.

## Memory use

### Signed release

We alternated between the welcome screen and the `orders` table in a read-only copy of the [SQLite sample](sample/lagoon.sqlite). Each scenario ran five times, with a fresh process and profile each time. We sampled memory **30 seconds after launch** and checked that the process had the sample file open. The table contains 720 orders and the default page size is 500 rows.

| State | Median footprint | Min–max | Median RSS |
|---|---:|---:|---:|
| Welcome screen | 63.8 MiB | 56.4–64.0 MiB | 77.5 MiB |
| SQLite orders table | 68.3 MiB | 61.6–70.8 MiB | 89.6 MiB |

macOS reports physical footprint (`ri_phys_footprint`) and resident size (RSS, `ri_resident_size`) separately. The two values overlap and should not be added together. Each is a snapshot of the main process, excluding the database server and other processes. One MiB is 1,048,576 bytes. [Release measurements](benchmarks/0.5.5/data/memory.csv)

### Loaded table tabs

We opened a native window in an optimized build of [0.5.5](https://github.com/chainofdive/AmberBeak/tree/a7b982cba83729f0b0167abfaf54e5d16ca694cd) with a [tab measurement patch](benchmarks/0.5.5/tabs-probe.patch). The probe opened successive 10,000-row tables on one SQLite connection. At each checkpoint it verified that **every open tab held 500 rows × 20 columns**. We sampled memory 0.5 seconds later. Each column reports the median across five fresh processes.

| Open tabs | Cells held | Pass 1 footprint | Pass 2 footprint |
|---|---:|---:|---:|
| 1 | 10,000 | 92.1 MiB | 91.7 MiB |
| 5 | 50,000 | 96.3 MiB | 94.9 MiB |
| 10 | 100,000 | 100.2 MiB | 98.3 MiB |

We subtracted the one-tab reading from the ten-tab reading within each process. The median increase was **7.8 MiB** in pass 1 and **6.9 MiB** in pass 2. The tables contained numeric IDs and short Korean and English strings. Large JSON values, BLOBs and additional connections can change memory use.

## Switching between loaded tabs

Each process made 100 switches across ten tabs. We pooled the 500 measurements from five processes in each pass. The timer started just before activating a tab and stopped at the next GPUI frame callback. We did not measure the full delay from a physical click to the display changing.

| Pass | System CPU idle | Median | p95 | Max |
|---|---:|---:|---:|---:|
| [1](benchmarks/0.5.5/data/tabs-1.jsonl) | 42% | 10.00 ms | 19.98 ms | 30.57 ms |
| [2](benchmarks/0.5.5/data/tabs-2.jsonl) | 0.5% | 9.94 ms | 48.88 ms | 144.39 ms |

![All 1,000 tab switches in order. No switch exceeded 50 ms in pass 1. In pass 2, 25 did.](benchmarks/0.5.5/tab-switches.svg)

Each panel shows one process, with its 100 switches in order from left to right. **Orange dots mark switches over 50 ms.** Ten switches exceeded 100 ms in pass 2, with at least one in each of the five runs.

Throughout this report, p95 is the observation at rank ⌈0.95 × n⌉ after sorting from fastest to slowest. That means the 19th value out of 20, or the 475th out of 500.

## Loading and scrolling local tables

We ran PostgreSQL 16.13 and MySQL 8.4 in Docker. After connecting, we opened a 10,000-row table once and refreshed the first page 19 times. Each timing covers the request, retrieval of 500 rows × 20 columns and metadata, and the next frame callback after the data was ready. Login time and remote network latency are outside this measurement.

| Database | Pass | Median | p95 | Max |
|---|---|---:|---:|---:|
| PostgreSQL | 1 | 20.20 ms | 53.93 ms | 57.02 ms |
| PostgreSQL | 2 | 40.55 ms | 121.31 ms | 138.92 ms |
| MySQL | 1 | 23.60 ms | 40.54 ms | 50.31 ms |
| MySQL | 2 | 45.29 ms | 99.93 ms | 246.29 ms |

The probe scrolled two rows per step and recorded 220 frame intervals per database per pass. The median was **10.00 ms** in all four cases. The p95 intervals were 10.97 and 10.95 ms for PostgreSQL, and 10.96 and 10.94 ms for MySQL. A 100 Hz display refreshes every 10 ms.

The original grid tool only outputs aggregates. [Pass 1 results](benchmarks/0.5.5/data/grid-1.txt) · [Pass 2 results](benchmarks/0.5.5/data/grid-2.txt)

## Startup

We launched an optimized build with the built-in 0.5.5 startup probe 20 times, each with a fresh profile. From just before starting the process to receiving the first frame signal, the **median was 1.09 s, p95 was 1.48 s and the maximum was 2.16 s**. Median system CPU idle was 1% during this test. We left system caches intact and did not connect to a database. [All 20 launches](benchmarks/0.5.5/data/startup.txt)

## CSV export

A separate release-mode test ran the app’s CSV export code against local PostgreSQL. The query generated a numeric ID and 19 fixed-length text columns. Each pass included 20 exports at each size. One million rows produced a file of about 254 MB.

| Rows | Pass | Median | p95 | Max | Median extra RSS |
|---|---|---:|---:|---:|---:|
| 100,000 | 1 | 1.34 s | 1.74 s | 1.76 s | 3.15 MiB |
| 100,000 | 2 | 1.16 s | 1.92 s | 2.22 s | 3.11 MiB |
| 1,000,000 | 1 | 9.14 s | 17.84 s | 18.51 s | 3.10 MiB |
| 1,000,000 | 2 | 14.68 s | 19.02 s | 30.16 s | 3.04 MiB |

**Extra RSS** is the highest observed RSS of the export test process during the export, minus its RSS just after connecting. Sampling about every 10 ms can miss shorter peaks. We checked the header column count, row order and every row’s contents in all 80 files. Timings exclude verification. [Pass 1 logs](benchmarks/0.5.5/data/export-1.txt) · [Pass 2 logs](benchmarks/0.5.5/data/export-2.txt)

## System load during each test

We recorded system-wide CPU idle with `iostat` at five-second intervals, dropping the first report, which covers time since boot. Counts in parentheses are the number of samples. These figures include the benchmark’s own CPU use.

| Test | Pass 1 median idle | Pass 2 median idle |
|---|---:|---:|
| Signed app memory | 52% (60) | — |
| Startup | 1% (129) | — |
| Opening and switching tabs | 42% (3) | 0.5% (4) |
| Table loading and scrolling | 47% (4) | 0% (13) |
| CSV export | 17.5% (24) | 0% (68) |

Table measurements of system load include container setup and teardown. For CSV, we sampled about two minutes of pass 1 and the full second pass including setup and verification. Short sampling windows provide only a rough indication of load. [CPU idle samples](benchmarks/0.5.5/data/cpu-idle.csv)

## Check the numbers

Run this from the repository root with Python 3. It uses only the standard library. For the table and scrolling results, the script checks the structure and ordering of the reported aggregates.

```sh
python3 docs/benchmarks/0.5.5/summary.py
```

[Tools and reproduction steps](benchmarks/0.5.5/) · [Earlier validation notes](VALIDATION.md)
