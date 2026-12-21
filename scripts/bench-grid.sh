#!/usr/bin/env bash
# Open a real native window on a logged-in Mac. Use a --release binary with
# --features dbui-ui/startup-probe. Both servers and their data are temporary.
set -euo pipefail
binary="${1:?Pass the path to the desktop executable}"
[[ -x "$binary" ]] || { echo "Missing executable $binary" >&2; exit 1; }
binary="$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")"
cd "$(dirname "$0")/.."
umask 077
work="$(mktemp -d)"
export COMPOSE_PROJECT_NAME="amberbeakgrid$$" DBUI_PG_PORT=0 DBUI_MYSQL_PORT=0
cleanup() {
    docker compose down -v
    rm -rf -- "$work"
}
trap cleanup EXIT
docker compose up -d --wait --wait-timeout 180
pg="$(docker compose port postgres 5432 | awk -F: '{print $NF}')"
mysql="$(docker compose port mysql 3306 | awk -F: '{print $NF}')"

columns='id BIGINT PRIMARY KEY'
fields="i, '주문'"
for ((i=1; i<=19; i++)); do
    columns+=", c$i VARCHAR(60)"
    if ((i>1)); then fields+=", 'abcdefghijkl'"; fi
done
docker compose exec -T postgres psql -U postgres -d dbui_test -v ON_ERROR_STOP=1 <<SQL
CREATE TABLE grid_probe ($columns);
INSERT INTO grid_probe SELECT $fields FROM generate_series(1,10000) AS n(i);
SQL
docker compose exec -T -e MYSQL_PWD=dbui mysql mysql --default-character-set=utf8mb4 -uroot dbui_test <<SQL
CREATE TABLE grid_probe ($columns) CHARACTER SET utf8mb4;
SET SESSION cte_max_recursion_depth=11000;
INSERT INTO grid_probe WITH RECURSIVE n(i) AS (
    SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000
) SELECT $fields FROM n;
SQL

probe() {
    echo "Running $1"
    AMBERBEAK_CONFIG_DIR="$work/$1" AMBERBEAK_STARTUP_PROBE=1 \
    AMBERBEAK_GRID_PROBE="$1" AMBERBEAK_GRID_PORT="$2" \
    python3 - "$binary" <<'PY'
import subprocess, sys
try:
    p = subprocess.run([sys.argv[1]], timeout=80, text=True,
                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
except subprocess.TimeoutExpired as e:
    sys.exit(f"Window timed out. Keep the display awake and the app visible. {e.output!r}")
print(p.stdout, flush=True)
p.check_returncode()
if "AMBERBEAK_GRID_DONE" not in p.stdout:
    sys.exit("Missing grid measurements. Check the startup-probe feature.")
PY
}
probe pg "$pg"
probe mysql "$mysql"
