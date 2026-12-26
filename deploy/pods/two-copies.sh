#!/usr/bin/env bash
# The proof that several copies of Remind work together: two APIs and two workers from the finished
# image, with a disk that can't be written. See README.md for what each step checks.
#
#   deploy/pods/two-copies.sh IMAGE
#   OLD_IMAGE=silicon-remind:old deploy/pods/two-copies.sh IMAGE   # also: the version before next to this one
set -u
source "$(dirname "$0")/test/start.sh"

# A database whose certificate another authority signed must be refused.
if CHECKED=${CHECKED/rds/other} migrate >"$WORK/refused" 2>&1; then
  fail "a database with an unknown certificate was accepted"
elif grep -qi 'certificate' "$WORK/refused"; then
  pass "a database with an unknown certificate is refused"
else
  fail "another problem than the certificate: $(tail -3 "$WORK/refused")"
fi

# The live database is still version 17: the same tables must work there.
database "$RUN-db17" db17 postgres:17-alpine /var/lib/postgresql/data
if migrate db17 >"$WORK/migrate" 2>&1; then pass "migrate on PostgreSQL 17"; else fail "migrate on PostgreSQL 17: $(tail -5 "$WORK/migrate")"; fi
docker rm -f -v "$RUN-db17" >/dev/null

if [ -n "${OLD_IMAGE:-}" ]; then
  # As it will be live: the tables and the rights of the old version, then this version's tables.
  OLD=("${SETTINGS[@]}" -e ACCOUNTS_URL=http://accounts.localhost:9000 -e REMIND_TING_URL=http://ting.localhost:9000
    -e REMIND_BIND_ADDR=0.0.0.0:8080 -e REMIND_WORKER_OPERATIONAL_BIND_ADDR=0.0.0.0:8080)
  docker run --rm --name "$RUN-old-migrate" "${POD[@]}" \
    -e "REMIND_MIGRATOR_DATABASE_URL=$(address remind_owner remind)" \
    -e "REMIND_TEST_MIGRATOR_DATABASE_URL=$(address remind_testing remind_testing)" \
    --entrypoint /usr/local/bin/remind-migrate "$OLD_IMAGE" || die "the old version cannot make its tables"
  grants
fi
migrate >"$WORK/migrate" 2>&1 || die "migrate: $(tail -5 "$WORK/migrate")"
migrate >"$WORK/migrate" 2>&1 || die "migrate a second time: $(tail -5 "$WORK/migrate")"
pass "migrate, and once more without a change"

if [ -n "${OLD_IMAGE:-}" ]; then
  for n in 1 2; do
    docker run -d --name "$RUN-api-$n" "${POD[@]}" "${OLD[@]}" "$OLD_IMAGE" >/dev/null
    docker run -d --name "$RUN-worker-$n" "${POD[@]}" "${OLD[@]}" --entrypoint /usr/local/bin/remind-worker "$OLD_IMAGE" >/dev/null
  done
  step two-copies ready "http://$RUN-"{api-1,api-2,worker-1,worker-2}":8080/health/ready"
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

docker exec "$RUN-node" node /test/two-copies.mjs stop_api & busy=$!
until docker exec "$RUN-node" test -e /tmp/busy; do sleep 0.2; done
sleep 3
stop "$RUN-api-1"
if wait "$busy"; then PASSED=$((PASSED + 1)); else FAILED=$((FAILED + 1)); fi

docker rm -f "$RUN-"{api-1,api-2,worker-1,worker-2} >/dev/null
copies
step two-copies restarted

# 3 before the copies start, twice all copies ready, 11 tests and 2 stops; 2 more with the old version.
steps=18
[ -z "${OLD_IMAGE:-}" ] || steps=20
finish "$steps"
