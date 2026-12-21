#!/usr/bin/env bash
# Exercise SQLx and Redis TLS clients against disposable local servers.
# No AWS credentials, account, or system certificate changes are required.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
work="$(mktemp -d)"
export COMPOSE_PROJECT_NAME="amberbeaktls$$" DBUI_PG_PORT=0 DBUI_MYSQL_PORT=0
redis_id=""
cleanup() {
    if [[ -n "$redis_id" ]]; then docker rm -fv "$redis_id" >/dev/null || true; fi
    docker compose down -v
    rm -rf -- "$work"
}
trap cleanup EXIT
docker compose up -d --wait --wait-timeout 180 postgres mysql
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

# A TLS-only test account on the disposable MySQL server. The command must
# use its own profile and must never consult a developer's desktop keychain.
docker compose exec -T -e MYSQL_PWD=dbui mysql mysql -uroot <<'SQL'
CREATE USER 'ab_probe'@'%' REQUIRE SSL;
GRANT SELECT ON dbui_test.* TO 'ab_probe'@'%';
SQL
export AMBERBEAK_CONFIG_DIR="$work/profile"
mkdir -p "$work/project/.idea"
cat >"$work/project/.idea/dataSources.xml" <<XML
<project><component name="DataSourceManagerImpl">
  <data-source name="TLS" uuid="1"><jdbc-url>jdbc:mysql://localhost:$AMBERBEAK_TLS_MYSQL/dbui_test?sslMode=VERIFY_IDENTITY</jdbc-url></data-source>
  <data-source name="Invalid SAN" uuid="2"><jdbc-url>jdbc:mysql://127.0.0.1:$AMBERBEAK_TLS_MYSQL/dbui_test?user=ab_probe</jdbc-url></data-source>
</component></project>
XML
cat >"$work/project/.idea/dataSources.local.xml" <<'XML'
<project><component name="dataSourceStorageLocal"><data-source uuid="1"><user-name>ab_probe</user-name></data-source></component></project>
XML
amberbeak_test_cli() {
    cargo run --quiet --locked -p amberbeak-cli -- "$@" --json
}
amberbeak_test_cli import datagrip --from "$work/project" --ca "$work/ca.crt" --apply
amberbeak_test_cli doctor TLS --connect --no-keychain | grep -F '"live_verified":true'
if amberbeak_test_cli doctor 'Invalid SAN' --connect --no-keychain >"$work/failure.json"; then
    echo "Accepted a hostname outside the certificate SAN" >&2
    exit 1
fi
grep -F 'TLS verification failed' "$work/failure.json"

# Start a separate TLS-only Redis with example ACL users. The server never
# sees the signing key, the developer's profile or the database under test.
mkdir "$work/redis"
cp "$work/server.key" "$work/server.crt" "$work/ca.crt" "$work/redis/"
cat >"$work/redis/redis.conf" <<'REDIS'
port 0
tls-port 6379
tls-cert-file /fixture/server.crt
tls-key-file /fixture/server.key
tls-ca-cert-file /fixture/ca.crt
tls-auth-clients no
save ""
appendonly no
user default on >ab-example-password ~* &* +@all
user helper on >ab-example-password ~* &* +@all
user browsable on >ab-example-password ~* &* +@read +ping +select -watch
REDIS
redis_id="$(docker run -d -p 127.0.0.1::6379 --user "$(id -u):$(id -g)" -w /tmp \
    --mount "type=bind,src=$work/redis,dst=/fixture,readonly" \
    redis:7.2-alpine redis-server /fixture/redis.conf)"
export AB_TEST_REDIS_TLS_PORT="$(docker port "$redis_id" 6379/tcp | awk -F: '{print $NF}')"
export AB_TEST_REDIS_CA="$work/ca.crt"
for _ in {1..30}; do
    if docker exec -e REDISCLI_AUTH=ab-example-password "$redis_id" \
        redis-cli --tls --cacert /fixture/ca.crt -h localhost ping 2>/dev/null | grep -Fxq PONG; then break; fi
    sleep 1
done
cargo test --locked -p dbui-driver --test redis verified_tls_password_acl_and_wrong_host -- --ignored
