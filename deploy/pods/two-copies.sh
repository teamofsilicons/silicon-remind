#!/usr/bin/env bash
# The proof that several copies of Remind work together: two APIs and two workers from the finished
# image, with a disk that can't be written. See README.md for what each step checks.
#
#   deploy/pods/two-copies.sh                     # builds the image first
#   IMAGE=silicon-remind:pod deploy/pods/two-copies.sh
#   OLD_IMAGE=silicon-remind:0.7.2 deploy/pods/two-copies.sh   # also: the version before next to this one
set -u
source "$(dirname "$0")/test/start.sh"

# The certificate of the database. The image holds the authorities of Amazon's databases; one that
# somebody else signed must be refused, and accepted once its own authority is named.
{
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Authority of this test" -keyout "$WORK/ca-key.pem" -out "$WORK/ca.pem"
  openssl req -newkey rsa:2048 -nodes -subj /CN=db -keyout "$WORK/key.pem" -out "$WORK/request.pem"
  printf 'subjectAltName=DNS:db\n' >"$WORK/names"
  openssl x509 -req -days 2 -in "$WORK/request.pem" -CA "$WORK/ca.pem" -CAkey "$WORK/ca-key.pem" -CAcreateserial \
    -extfile "$WORK/names" -out "$WORK/cert.pem"
} >"$WORK/openssl" 2>&1 || die "no certificate: $(tail -3 "$WORK/openssl")"
for file in key cert; do docker cp "$WORK/$file.pem" "$RUN-db:/tmp/$file.pem" >/dev/null; done
docker exec "$RUN-db" sh -c 'cp /tmp/key.pem /tmp/cert.pem /var/lib/postgresql/ && chown postgres /var/lib/postgresql/*.pem && chmod 600 /var/lib/postgresql/key.pem'
sql "ALTER SYSTEM SET ssl_cert_file='/var/lib/postgresql/cert.pem'" postgres
sql "ALTER SYSTEM SET ssl_key_file='/var/lib/postgresql/key.pem'" postgres
sql "ALTER SYSTEM SET ssl=on" postgres
sql "SELECT pg_reload_conf()" postgres >/dev/null
OWNER="postgres://remind_owner:only-for-this-test@db:5432/remind?sslmode=verify-full&sslrootcert="
if MIGRATOR="$OWNER/opt/silicon-remind/aws-rds-global-bundle.pem" migrate "$IMAGE" >"$WORK/refused" 2>&1; then
  say "FAIL a database with an unknown certificate was accepted"; FAILED=1
elif grep -qi 'certificate\|UnknownIssuer' "$WORK/refused"; then
  say "PASS a database whose certificate Amazon did not sign is refused"
else
  say "FAIL another problem than the certificate: $(tail -3 "$WORK/refused")"; FAILED=1
fi

if [ -n "${OLD_IMAGE:-}" ]; then
  # As it will be live: the tables and the rights of the old version, then this version's tables.
  OLD=("${SETTINGS[@]}" -e ACCOUNTS_URL=http://accounts.localhost:9000 -e REMIND_TING_URL=http://ting.localhost:9000
    -e REMIND_BIND_ADDR=0.0.0.0:8080 -e REMIND_WORKER_OPERATIONAL_BIND_ADDR=0.0.0.0:8080)
  docker run --rm --name "$RUN-old-migrate" "${POD[@]}" \
    -e REMIND_MIGRATOR_DATABASE_URL=postgres://remind_owner:only-for-this-test@db:5432/remind \
    -e "REMIND_TEST_MIGRATOR_DATABASE_URL=$TEST_DATABASE" --entrypoint /usr/local/bin/remind-migrate "$OLD_IMAGE" \
    || die "the old version cannot make its tables"
  grants
fi
docker run --rm -i -v "$RUN-ca:/ca" node:24-alpine sh -c 'cat >/ca/ca.pem' <"$WORK/ca.pem"
MIGRATOR="$OWNER/ca/ca.pem" migrate "$IMAGE" -v "$RUN-ca:/ca:ro" >"$WORK/migrate" 2>&1 || die "migrate: $(tail -5 "$WORK/migrate")"
migrate "$IMAGE" >"$WORK/migrate" 2>&1 || die "migrate a second time: $(tail -5 "$WORK/migrate")"
say "PASS migrate over a checked connection, and once more without a change"

if [ -n "${OLD_IMAGE:-}" ]; then
  for n in 1 2; do
    docker run -d --name "$RUN-api-$n" "${POD[@]}" "${OLD[@]}" "$OLD_IMAGE" >/dev/null
    docker run -d --name "$RUN-worker-$n" "${POD[@]}" "${OLD[@]}" --entrypoint /usr/local/bin/remind-worker "$OLD_IMAGE" >/dev/null
  done
  step two-copies ready "http://$RUN-"{api-1,api-2,worker-1,worker-2}":8080/health/ready"
  say "the old version is ready with the new tables"
  step two-copies before
  docker rm -f "$RUN-"{api-1,api-2,worker-1,worker-2} >/dev/null
else
  grants
fi

copies
idle() { docker stats --no-stream --format '{{.Name}} {{.MemUsage}}' "$RUN-"{api-1,api-2,worker-1,worker-2} | sed "s/^$RUN-//; s# / .*##" | tr '\n' ' '; }
sleep 5
say "memory when idle: $(idle)"

step two-copies shared
step two-copies zones

# The highest memory and the most connections while many reminders go out.
( while [ ! -e "$WORK/enough" ]; do idle >>"$WORK/memory"; echo >>"$WORK/memory"; done ) &
( while [ ! -e "$WORK/enough" ]; do
    sql "SELECT client_addr, count(*) FROM pg_stat_activity WHERE usename IN ('remind_runtime', 'remind_testing') GROUP BY 1" >>"$WORK/connections"; sleep 0.3
  done ) &
step two-copies many
step two-copies crowd
touch "$WORK/enough"; wait
say "highest memory: $(awk '{ for (i = 1; i < NF; i += 2) { v = $(i + 1) + 0; if ($(i + 1) ~ /KiB/) v /= 1024; if (v > m[$i]) m[$i] = v } }
  END { for (n in m) printf "%s %.1fMiB ", n, m[n] }' "$WORK/memory")"
say "most connections of one copy: $(cut -d'|' -f2 "$WORK/connections" | sort -n | tail -1)"

step two-copies slow
step two-copies retry
step two-copies limits

step two-copies stop_begin
sender=$(docker exec "$RUN-node" cat /tmp/sender)
for n in 1 2; do
  [ "$(docker inspect -f "{{(index .NetworkSettings.Networks \"$RUN\").IPAddress}}" "$RUN-worker-$n")" = "$sender" ] && stop "$RUN-worker-$n"
done
step two-copies stop_end

step two-copies stop_api & busy=$!
until docker exec "$RUN-node" test -e /tmp/busy; do sleep 0.2; done
sleep 3
stop "$RUN-api-1"
wait "$busy" || FAILED=1

docker rm -f "$RUN-"{api-1,api-2,worker-1,worker-2} >/dev/null
copies
step two-copies restarted

[ "$FAILED" = 0 ] && say "all steps passed" || { say "some steps failed"; exit 1; }
