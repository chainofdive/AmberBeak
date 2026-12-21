#!/usr/bin/env bash
# Exercise both SQLx TLS clients against two new, disposable local servers.
# No AWS credentials, account, or system certificate changes are required.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
work="$(mktemp -d)"
export COMPOSE_PROJECT_NAME="amberbeaktls$$" DBUI_PG_PORT=0 DBUI_MYSQL_PORT=0
cleanup() {
    docker compose down -v
    rm -rf -- "$work"
}
trap cleanup EXIT
docker compose up -d --wait --wait-timeout 180
export AMBERBEAK_TLS_PG="$(docker compose port postgres 5432 | awk -F: '{print $NF}')"
export AMBERBEAK_TLS_MYSQL="$(docker compose port mysql 3306 | awk -F: '{print $NF}')"

openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj '/CN=AmberBeak Test CA' \
    -keyout "$work/ca.key" -out "$work/ca.crt" -addext 'basicConstraints=critical,CA:TRUE' 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj '/CN=localhost' \
    -keyout "$work/server.key" -out "$work/server.csr" 2>/dev/null
printf 'subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' > "$work/ext"
openssl x509 -req -in "$work/server.csr" -CA "$work/ca.crt" -CAkey "$work/ca.key" \
    -CAcreateserial -days 1 -extfile "$work/ext" -out "$work/server.crt"
export AMBERBEAK_TLS_CA="$work/ca.crt"
for db in postgres mysql; do
    for file in ca.crt server.crt server.key; do
        docker compose cp "$work/$file" "$db:/tmp/$file"
    done
    docker compose exec -T -u root "$db" sh -c "chown $db /tmp/server.key /tmp/server.crt /tmp/ca.crt && chmod 600 /tmp/server.key"
done

docker compose exec -T postgres psql -U postgres -v ON_ERROR_STOP=1 <<'SQL'
ALTER SYSTEM SET ssl = 'on';
ALTER SYSTEM SET ssl_cert_file = '/tmp/server.crt';
ALTER SYSTEM SET ssl_key_file = '/tmp/server.key';
SELECT pg_reload_conf();
SQL
docker compose exec -T -e MYSQL_PWD=dbui mysql mysql -uroot <<'SQL'
SET GLOBAL ssl_ca='/tmp/ca.crt', ssl_cert='/tmp/server.crt', ssl_key='/tmp/server.key';
ALTER INSTANCE RELOAD TLS;
SQL

# The temporary users each accept one synthetic token as a password. They do
# not emulate AWS policy or the server-side RDS authentication plugin.
for port in "$AMBERBEAK_TLS_PG" "$AMBERBEAK_TLS_MYSQL"; do
    [[ "$port" =~ ^[0-9]+$ ]] && [[ "$port" != 0 ]] || exit 1
done
docker compose exec -T postgres psql -U postgres -v ON_ERROR_STOP=1 \
    -c "CREATE ROLE rotated LOGIN PASSWORD 'localhost:$AMBERBEAK_TLS_PG/?Action=connect&X-Amz-Signature=example'"
docker compose exec -T -e MYSQL_PWD=dbui mysql mysql -uroot \
    -e "CREATE USER 'rotated'@'%' IDENTIFIED BY 'localhost:$AMBERBEAK_TLS_MYSQL/?Action=connect&X-Amz-Signature=example';"
cargo test --locked -p dbui-driver --lib local_tls_ -- --ignored --nocapture
