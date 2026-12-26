# Shared by two-copies.sh and backend-test.sh: a database, the stand-ins and the copies of Remind,
# all in containers of their own network. Nothing is opened on this computer's network, and
# everything is removed at the end, also after a failure. Needs docker, bash and openssl.
#
#   IMAGE      the image to test; without it, it is built from this repo
#   REMIND_PODS_DB   the database's image, postgres:17-alpine

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
RUN=silicon-remind-$$
IMAGE=${IMAGE:-}
FAILED=0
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
  [ -n "${BUILT:-}" ] && docker rmi "$BUILT" >/dev/null 2>&1
  rm -rf "$WORK"
  exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

say() { printf '%s\n' "$*"; }
die() { say "FAIL $*"; exit 1; }
sql() { docker exec -i "$RUN-db" psql -X -q -At -v ON_ERROR_STOP=1 -U postgres -d "${2:-remind}" -c "$1"; }

if [ -z "$IMAGE" ]; then
  IMAGE=$RUN BUILT=$RUN
  docker build --quiet --platform linux/arm64 --tag "$IMAGE" "$ROOT" >/dev/null || die "the image does not build"
fi
say "image: $(docker image inspect -f '{{.Size}}' "$IMAGE" | awk '{printf "%.1f MB", $1/1000000}'), $(docker image inspect -f '{{.Os}}/{{.Architecture}}, user {{.Config.User}}' "$IMAGE")"

docker network create "$RUN" >/dev/null || die "no network"

# The database: one user owns and changes the tables, the programs use a restricted one.
docker run -d --name "$RUN-db" --network "$RUN" --network-alias db --tmpfs /var/lib/postgresql/data \
  -e POSTGRES_PASSWORD=only-for-this-test "${REMIND_PODS_DB:-postgres:17-alpine}" >/dev/null || die "no database"
for _ in $(seq 60); do docker exec "$RUN-db" pg_isready -q -h 127.0.0.1 -U postgres && break; sleep 1; done
sql "CREATE ROLE remind_owner LOGIN PASSWORD 'only-for-this-test';
     CREATE ROLE remind_runtime LOGIN PASSWORD 'only-for-this-test' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOINHERIT NOBYPASSRLS;
     CREATE ROLE remind_testing LOGIN PASSWORD 'only-for-this-test' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOINHERIT NOBYPASSRLS;" postgres
sql "CREATE DATABASE remind OWNER remind_owner" postgres
sql "CREATE DATABASE remind_testing" postgres
sql "REVOKE CREATE ON SCHEMA public FROM PUBLIC" remind
sql "GRANT CREATE, TEMPORARY ON DATABASE remind_testing TO remind_testing; GRANT USAGE, CREATE ON SCHEMA public TO remind_testing" remind_testing

# The stand-ins, which are also the client.
docker create --name "$RUN-node" --network "$RUN" --network-alias hooks -w /test \
  -e "API_1=http://$RUN-api-1:8080" -e "API_2=http://$RUN-api-2:8080" -e NODE_NO_WARNINGS=1 \
  node:24-alpine node /test/stand-ins.mjs >/dev/null || die "no stand-ins"
docker cp "$HERE/test/." "$RUN-node:/test/" >/dev/null
docker cp "$ROOT/openapi.yaml" "$RUN-node:/test/openapi.yaml" >/dev/null
docker start "$RUN-node" >/dev/null
NEIGHBOUR=$(docker inspect -f "{{(index .NetworkSettings.Networks \"$RUN\").IPAddress}}" "$RUN-node")

DATABASE=postgres://remind_runtime:only-for-this-test@db:5432/remind
TEST_DATABASE=postgres://remind_testing:only-for-this-test@db:5432/remind_testing
KEYRING='{"1":"'$(openssl rand -base64 32 | tr '+/' '-_' | tr -d '=\n')'"}'
SETTINGS=(
  -e "REMIND_DATABASE_URL=$DATABASE" -e "REMIND_TEST_DATABASE_URL=$TEST_DATABASE"
  -e REMIND_APP_SECRET=only-for-this-test-0123456789abcdef
  -e REMIND_ACCOUNTS_WEBHOOK_SECRET=whsec_only_for_this_test_0123456789abcdef
  -e REMIND_PROOF_ISSUERS=remind.schedules.read=interface
  -e REMIND_ENCRYPTION_CURRENT_VERSION=1 -e "REMIND_ENCRYPTION_KEYRING=$KEYRING"
  -e SILICON_ACCOUNTS_BACKEND_URL=http://accounts.localhost:9000
  -e SILICON_TING_BACKEND_URL=http://ting.localhost:9000
  # A short claim: ten webhooks of 2.5 s take longer than it.
  -e REMIND_WORKER_LEASE_SECONDS=18 -e REMIND_WEBHOOK_REQUEST_TIMEOUT_MS=4000
  -e REMIND_DATABASE_ACQUIRE_TIMEOUT_SECONDS=2 -e REMIND_DATABASE_STATEMENT_TIMEOUT_SECONDS=2
  -e REMIND_RETRY_BASE_DELAY_SECONDS=2
)
# As in a pod: nothing can be written, no extra rights, and the size of deploy/pod.yaml.
POD=(--network "$RUN" --read-only --cap-drop ALL --security-opt no-new-privileges
  --add-host "accounts.localhost:$NEIGHBOUR" --add-host "ting.localhost:$NEIGHBOUR")

api() { docker run -d --name "$RUN-api-$1" "${POD[@]}" --memory 256m "${SETTINGS[@]}" "$IMAGE" serve >/dev/null; }
worker() {
  docker run -d --name "$RUN-worker-$1" "${POD[@]}" --memory 256m "${SETTINGS[@]}" \
    -e REMIND_WORKER_OPERATIONAL_BIND_ADDR=0.0.0.0:8080 --entrypoint /remind-worker "$IMAGE" >/dev/null
}
# The addresses of the owner go to this command alone.
migrate() {
  docker run --rm --name "$RUN-migrate" "${POD[@]}" \
    -e "REMIND_MIGRATOR_DATABASE_URL=${MIGRATOR:-postgres://remind_owner:only-for-this-test@db:5432/remind}" \
    -e "REMIND_TEST_MIGRATOR_DATABASE_URL=$TEST_DATABASE" "${@:2}" "$1" migrate
}
grants() { docker exec -i "$RUN-db" psql -X -q -v ON_ERROR_STOP=1 -U remind_owner -d remind <"$ROOT/deploy/runtime-grants.sql"; }
copies() {
  api 1 && api 2 && worker 1 && worker 2 || die "a copy does not start"
  step two-copies ready "http://$RUN-"{api-1,api-2,worker-1,worker-2}":8080/readyz"
}

# Runs one step of a test file in the container of the stand-ins.
step() {
  docker exec "$RUN-node" node "/test/$1.mjs" "${@:2}" || { FAILED=1; return 1; }
}

# Tells a copy to stop, and checks that it ends by itself, without an error and in time.
stop() {
  local start code
  start=$(date +%s)
  docker stop -t 30 "$1" >/dev/null
  code=$(docker inspect -f '{{.State.ExitCode}}' "$1")
  if [ "$code" = 0 ] && [ $(($(date +%s) - start)) -le 25 ]; then
    say "PASS ${1#"$RUN"-} stopped by itself after $(($(date +%s) - start)) s"
  else
    say "FAIL ${1#"$RUN"-} stopped with code $code after $(($(date +%s) - start)) s"
    FAILED=1
  fi
}
