# Shared by the test scripts of this folder: a database, the stand-ins and the copies of Remind,
# all in containers of their own network. Nothing is opened on this computer's network, and
# everything is removed at the end, also after a failure. Needs docker, bash and openssl.
# The first argument of the script that uses this is the finished image to test.

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
RUN=silicon-remind-$$
IMAGE=${1:-}
POSTGRES=postgres:18-alpine
FAILED=0
PASSED=0
WORK=$(mktemp -d)

cleanup() {
  local code=$?
  trap - EXIT
  if [ "$code" != 0 ] || [ "$FAILED" != 0 ]; then
    for name in $(docker ps -aq --filter "name=$RUN-"); do
      echo "--- last lines of $(docker inspect -f '{{.Name}}' "$name")"
      docker logs --tail "${LOG_LINES:-15}" "$name" 2>&1 | cut -c1-400
    done
  fi
  docker ps -aq --filter "name=$RUN-" | xargs docker rm -f -v >/dev/null 2>&1
  docker volume rm "$RUN-ca" >/dev/null 2>&1
  docker network rm "$RUN" >/dev/null 2>&1
  rm -rf "$WORK"
  exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

say() { printf '%s\n' "$*"; }
die() { say "FAIL $*"; exit 1; }
pass() { say "PASS $*"; PASSED=$((PASSED + 1)); }
fail() { say "FAIL $*"; FAILED=$((FAILED + 1)); }
# The last word of a test script. It takes how many steps there must be, so that a step that
# never ran is noticed.
finish() {
  [ "$FAILED" = 0 ] || { say "$FAILED steps failed, $PASSED passed"; exit 1; }
  [ "$PASSED" = "$1" ] || { say "FAIL only $PASSED of $1 steps ran"; exit 1; }
  say "all $PASSED steps passed"
}
sql() { docker exec -i "${3:-$RUN-db}" psql -X -q -At -v ON_ERROR_STOP=1 -U postgres -d "${2:-remind}" -c "$1"; }

[ -n "$IMAGE" ] || { say "usage: $0 IMAGE"; exit 2; }
docker image inspect "$IMAGE" >/dev/null 2>&1 || die "there is no image $IMAGE"
say "image: $(docker image inspect -f '{{.Size}}' "$IMAGE" | awk '{printf "%.1f MB", $1/1000000}'), $(docker image inspect -f '{{.Os}}/{{.Architecture}}, user {{.Config.User}}' "$IMAGE")"

for name in "$POSTGRES" node:24-alpine; do
  docker image inspect "$name" >/dev/null 2>&1 || docker pull -q "$name" >/dev/null || die "no image $name"
done

docker network create "$RUN" >/dev/null || die "no network"

# The certificates, as every pod gets them at /certificates/rds.pem. The second authority there
# did not sign the database's certificate.
{
  for name in ca other; do
    openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=$name of this test" -keyout "$WORK/$name-key.pem" -out "$WORK/$name.pem"
  done
  openssl req -newkey rsa:2048 -nodes -subj /CN=db -keyout "$WORK/key.pem" -out "$WORK/request.pem"
  printf 'subjectAltName=DNS:db,DNS:full17,DNS:full18\n' >"$WORK/names"
  openssl x509 -req -days 2 -in "$WORK/request.pem" -CA "$WORK/ca.pem" -CAkey "$WORK/ca-key.pem" -CAcreateserial \
    -extfile "$WORK/names" -out "$WORK/cert.pem"
} >"$WORK/openssl" 2>&1 || die "no certificate: $(tail -3 "$WORK/openssl")"
docker volume create "$RUN-ca" >/dev/null
put() { docker run --rm -i -v "$RUN-ca:/certificates" node:24-alpine sh -c "cat >/certificates/$1"; }
put rds.pem <"$WORK/ca.pem" && put other.pem <"$WORK/other.pem" || die "no certificates in the volume"

# Starts a database that only takes encrypted connections. One user owns and changes the tables,
# the programs use restricted ones.
database() { # NAME ALIAS IMAGE
  docker run -d --name "$1" --network "$RUN" --network-alias "$2" --tmpfs "$4" \
    -e POSTGRES_PASSWORD=only-for-this-test "$3" >/dev/null || die "no database $3"
  for _ in $(seq 60); do docker exec "$1" pg_isready -q -h 127.0.0.1 -U postgres && break; sleep 1; done
  docker cp "$WORK/key.pem" "$1:/tmp/key.pem" >/dev/null
  docker cp "$WORK/cert.pem" "$1:/tmp/cert.pem" >/dev/null
  docker exec "$1" sh -c 'cd /tmp && chown postgres key.pem cert.pem && chmod 600 key.pem
    sed -i "s/^host all all all/hostssl all all all/" "$PGDATA/pg_hba.conf"'
  sql "ALTER SYSTEM SET ssl_cert_file='/tmp/cert.pem'" postgres "$1"
  sql "ALTER SYSTEM SET ssl_key_file='/tmp/key.pem'" postgres "$1"
  sql "ALTER SYSTEM SET ssl=on" postgres "$1"
  sql "SELECT pg_reload_conf()" postgres "$1" >/dev/null
  sql "CREATE ROLE remind_owner LOGIN PASSWORD 'only-for-this-test';
       CREATE ROLE remind_runtime LOGIN PASSWORD 'only-for-this-test' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOINHERIT NOBYPASSRLS;
       CREATE ROLE remind_testing LOGIN PASSWORD 'only-for-this-test' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOINHERIT NOBYPASSRLS;" postgres "$1"
  sql "CREATE DATABASE remind OWNER remind_owner" postgres "$1"
  sql "CREATE DATABASE remind_testing" postgres "$1"
  sql "REVOKE CREATE ON SCHEMA public FROM PUBLIC" remind "$1"
  sql "GRANT CREATE, TEMPORARY ON DATABASE remind_testing TO remind_testing; GRANT USAGE, CREATE ON SCHEMA public TO remind_testing" remind_testing "$1"
}
database "$RUN-db" db "$POSTGRES" /var/lib/postgresql

# The stand-ins, which are also the client.
docker create --name "$RUN-node" --network "$RUN" --network-alias hooks -w /test \
  -e "API_1=http://$RUN-api-1:8080" -e "API_2=http://$RUN-api-2:8080" -e NODE_NO_WARNINGS=1 \
  node:24-alpine node /test/stand-ins.mjs >/dev/null || die "no stand-ins"
docker cp "$HERE/test/." "$RUN-node:/test/" >/dev/null
docker cp "$ROOT/openapi.yaml" "$RUN-node:/test/openapi.yaml" >/dev/null
docker start "$RUN-node" >/dev/null
NEIGHBOUR=$(docker inspect -f "{{(index .NetworkSettings.Networks \"$RUN\").IPAddress}}" "$RUN-node")

CHECKED='?sslmode=verify-full&sslrootcert=/certificates/rds.pem'
address() { printf 'postgres://%s:only-for-this-test@%s:5432/%s%s' "$1" "${3:-db}" "$2" "$CHECKED"; }
KEYRING='{"1":"'$(openssl rand -base64 32 | tr '+/' '-_' | tr -d '=\n')'"}'
SETTINGS=(
  -e "REMIND_DATABASE_URL=$(address remind_runtime remind)"
  -e "REMIND_TEST_DATABASE_URL=$(address remind_testing remind_testing)"
  -e REMIND_APP_SECRET=only-for-this-test-0123456789abcdef
  -e REMIND_ACCOUNTS_WEBHOOK_SECRET=whsec_only_for_this_test_0123456789abcdef
  -e REMIND_PROOF_ISSUERS=remind.schedules.read=interface
  -e REMIND_ENCRYPTION_CURRENT_VERSION=1 -e "REMIND_ENCRYPTION_KEYRING=$KEYRING"
  -e SILICON_ACCOUNTS_BACKEND_URL=http://accounts.localhost:9000
  -e SILICON_TING_BACKEND_URL=http://ting.localhost:9000
)
# A short claim, for the tests that have to outlast it: ten webhooks of 2.5 s take longer.
SHORT=(
  -e REMIND_WORKER_LEASE_SECONDS=18 -e REMIND_WEBHOOK_REQUEST_TIMEOUT_MS=4000
  -e REMIND_DATABASE_ACQUIRE_TIMEOUT_SECONDS=2 -e REMIND_DATABASE_STATEMENT_TIMEOUT_SECONDS=2
  -e REMIND_RETRY_BASE_DELAY_SECONDS=2
)
# As in a pod: nothing can be written, no extra rights, the certificates, and the size of deploy/pod.yaml.
POD=(--network "$RUN" -v "$RUN-ca:/certificates:ro" --read-only --cap-drop ALL --security-opt no-new-privileges
  --add-host "accounts.localhost:$NEIGHBOUR" --add-host "ting.localhost:$NEIGHBOUR")

api() { docker run -d --name "$RUN-api-$1" "${POD[@]}" --memory 256m "${SETTINGS[@]}" "$IMAGE" serve >/dev/null; }
worker() {
  docker run -d --name "$RUN-worker-$1" "${POD[@]}" --memory 128m "${SETTINGS[@]}" \
    -e REMIND_WORKER_OPERATIONAL_BIND_ADDR=0.0.0.0:8080 --entrypoint /remind-worker "$IMAGE" >/dev/null
}
# The addresses of the owner go to this command alone. It runs with the checks of production.
migrate() { # [HOST]
  docker run --rm --name "$RUN-migrate" "${POD[@]}" -e REMIND_ENVIRONMENT=production \
    -e "REMIND_MIGRATOR_DATABASE_URL=$(address remind_owner remind "${1:-db}")" \
    -e "REMIND_TEST_MIGRATOR_DATABASE_URL=$(address remind_testing remind_testing "${1:-db}")" "$IMAGE" migrate
}
grants() { docker exec -i "$RUN-db" psql -X -q -v ON_ERROR_STOP=1 -U remind_owner -d remind <"$ROOT/deploy/runtime-grants.sql" || die "no rights for remind_runtime"; }
copies() {
  api 1 && api 2 && worker 1 && worker 2 || die "a copy does not start"
  step two-copies ready "http://$RUN-"{api-1,api-2,worker-1,worker-2}":8080/readyz"
}

# Runs one step of a test file in the container of the stand-ins.
step() {
  if docker exec "$RUN-node" node "/test/$1.mjs" "${@:2}"; then PASSED=$((PASSED + 1)); else
    FAILED=$((FAILED + 1))
    return 1
  fi
}

# Tells a copy to stop, and checks that it ends by itself, without an error and in time.
stop() {
  local start code
  start=$(date +%s)
  docker stop -t 30 "$1" >/dev/null
  code=$(docker inspect -f '{{.State.ExitCode}}' "$1")
  if [ "$code" = 0 ] && [ $(($(date +%s) - start)) -le 25 ]; then
    pass "${1#"$RUN"-} stopped by itself after $(($(date +%s) - start)) s"
  else
    fail "${1#"$RUN"-} stopped with code $code after $(($(date +%s) - start)) s"
  fi
}
