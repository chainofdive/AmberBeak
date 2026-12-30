#!/bin/bash
# Execute in the isolated src directory created by prepare.sh.
set -euo pipefail
[[ -f scripts/bench-csv.py && -f docker-compose.yml ]]
export COMPOSE_PROJECT_NAME="amberbeakcsv055bench$$" DBUI_PG_PORT=0
trap 'docker compose down -v >&2' EXIT
docker compose up -d --wait --wait-timeout 140 postgres >&2
port=$(docker compose port postgres 5432 | awk -F: '{print $NF}')
[[ "$port" =~ ^[1-9][0-9]+$ ]]
export DBUI_PG_PORT="$port"
python3 scripts/bench-csv.py --runs 20
