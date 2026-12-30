# Reproducing the 0.5.5 benchmarks

[English report](../../PERFORMANCE.md) · [한국어 결과](../../PERFORMANCE.ko.md) · [Data](data/) · [Source revision](https://github.com/chainofdive/AmberBeak/tree/a7b982cba83729f0b0167abfaf54e5d16ca694cd)

## Check the published data · 원자료 검산

From the repository root, run the following with Python 3.9 or later. No app, server or third-party Python packages are needed.

저장소 루트에서 아래 명령을 실행하면 앱이나 DB를 띄우지 않고 원자료를 다시 집계합니다. Python 3.9 이상에서 표준 라이브러리만 사용합니다.

```sh
python3 docs/benchmarks/0.5.5/summary.py
```

The script prints JSON. A suffix of `-1` or `-2` identifies the pass for each workload. Startup and signed-app memory have one set of measurements each.

| Input | What it contains |
|---|---|
| [memory.csv](data/memory.csv) | Five pairs of signed-app launches. Values in bytes are divided by 1,048,576 for MiB. |
| [tabs-1.jsonl](data/tabs-1.jsonl) · [tabs-2.jsonl](data/tabs-2.jsonl) | One process per line. The three memory checkpoints and 100 callback timings are kept in order. Each row of the [chart](tab-switches.svg) uses one file. |
| [grid-1.txt](data/grid-1.txt) · [grid-2.txt](data/grid-2.txt) | The original tool reports counts, medians, p95s and maxima only. Individual timings cannot be recovered from these files. |
| [startup.txt](data/startup.txt) | Time to the first frame signal and RSS 30 seconds later. This RSS comes from the startup probe. The signed-app results use `memory.csv`. |
| [export-1.txt](data/export-1.txt) · [export-2.txt](data/export-2.txt) | Elapsed seconds, additional RSS and peak RSS for each export. Each process checks all rows after timing ends. |
| [cpu-idle.csv](data/cpu-idle.csv) | System-wide CPU idle percentages. The interval counter restarts at 1 for each stage. |

The script recomputes statistics before checking the rounded startup and CSV summaries. It keeps the tool’s original summary precision where individual observations were printed with fewer decimals. It checks aggregate grid output for expected counts and ordering. The CPU file is optional for a fresh run.

## Run the workloads · 직접 측정

Use an Apple Silicon Mac with a logged-in desktop, Xcode command line tools, Rust, Python 3, Docker Compose and a local checkout with the `v0.5.5` tag. The recorded run used Rust 1.100.0 and Python 3.12.0. Set `APP` to the [signed 0.5.5 app](https://github.com/chainofdive/AmberBeak/releases/tag/v0.5.5). Keep the display awake and leave the test windows open. Some take focus.

Apple Silicon Mac에 0.5.5 앱과 해당 태그가 있는 저장소를 준비하세요. Xcode 명령행 도구, Rust, Python 3, Docker Compose가 필요합니다. 아래 `APP`을 설치 경로에 맞추세요. 테스트 창이 포커스를 가져올 수 있습니다. 측정이 끝날 때까지 화면을 켜 두고 테스트 창을 그대로 두세요.

### 1. Prepare the binaries · 측정용 빌드 준비

Run from the repository root in Bash. [prepare.sh](prepare.sh) extracts the tagged source into a fresh temporary directory. It builds the original startup and grid probe and the CSV test before applying the [tab-only patch](tabs-probe.patch) in that directory. The checkout and installed app stay unchanged.

저장소 루트에서 Bash로 실행합니다. 태그의 소스를 임시 폴더에 풀고 기존 측정 도구를 빌드합니다. 탭 전환용 패치는 이 임시 소스에만 적용됩니다.

```bash
TOOLS="$PWD/docs/benchmarks/0.5.5"
APP="$HOME/Applications/AmberBeak.app"
BENCH=$(bash "$TOOLS/prepare.sh")
```

The SHA-256 of the measured `Contents/MacOS/AmberBeak` executable was `f1607a494954cfccdc5fef7009ec3468d1c1ebc95fc44553dc7fc365f384bf5c`. The release ZIP has a separate digest.

### 2. Collect the results · 측정 및 집계

Continue in the same shell. The [sampler](bench-memory-macos.py) creates a new profile for each process. The grid and export tools create temporary Docker projects on loopback ports and remove their containers and volumes afterwards. Each export needs up to 260 MB of temporary space. The startup test alone takes about 11 minutes.

같은 터미널에서 이어서 실행합니다. 프로세스마다 별도 임시 프로필을 사용합니다. 테이블과 CSV 실험은 로컬 테스트용 컨테이너와 볼륨을 만들고 종료 시 정리합니다. CSV 파일 하나에 최대 약 260MB의 임시 공간이 필요합니다. 앱 시작 실험만 약 11분 걸립니다.

```bash
(
  set -euo pipefail
  cd "$BENCH/src"
  export CARGO_TARGET_DIR="$BENCH/target"
  out="$BENCH/data"

  run_tabs_and_grid() {
    python3 scripts/bench-memory-macos.py --tabs "$BENCH/tabs" --runs 5 > "$out/tabs-$1.jsonl"
    DBUI_REDIS_TEST_PORT=0 bash scripts/bench-grid.sh "$BENCH/probe" > "$BENCH/grid-$1.log" 2>&1
    grep -E '^(Running |(frame|page)_ms |AMBERBEAK_GRID_DONE)' "$BENCH/grid-$1.log" > "$out/grid-$1.txt"
  }

  bash "$TOOLS/export.sh" > "$out/export-1.txt"
  run_tabs_and_grid 1
  python3 scripts/bench-memory-macos.py "$APP" --runs 5 --seconds 30 > "$out/memory.csv"
  python3 scripts/bench-macos.py "$BENCH/probe" --runs 20 > "$out/startup.txt"
  run_tabs_and_grid 2
  bash "$TOOLS/export.sh" > "$out/export-2.txt"
  python3 "$TOOLS/summary.py" "$out"
)
```

The loopback databases use the tagged [Compose file](https://github.com/chainofdive/AmberBeak/blob/v0.5.5/docker-compose.yml). The image tags can resolve to newer patch versions. The original measurements used PostgreSQL 16.13 and MySQL 8.4. The test inputs are generated locally or copied from the [SQLite sample](../../sample/lagoon.sqlite).

To record system load, run `iostat -n0 -w 5` separately for each stage. Skip the first line of numbers and record the CPU idle column. The original background workload was not scripted. An initial tab-probe setup attempt timed out before producing a sample. After extending the wait for a signal from 15 to 65 seconds, all ten recorded runs completed.

시스템 부하를 보려면 단계별로 별도 터미널에서 `iostat -n0 -w 5`를 실행하고 첫 번째 숫자 행을 제외한 CPU 유휴율을 확인하세요. 당시의 배경 작업은 자동으로 재현되지 않습니다. 탭 측정 준비 중 첫 시도는 신호 대기 시간이 지나 기록이 없었습니다. 대기 한도를 15초에서 65초로 늘린 후 본 실험 10회는 모두 완료됐습니다.

The temporary source, binaries and new results remain in `$BENCH` for inspection. 임시 소스와 빌드 결과, 새 측정값은 `$BENCH`에서 확인할 수 있습니다.
