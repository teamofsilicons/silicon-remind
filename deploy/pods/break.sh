#!/usr/bin/env bash
# The proof that nothing is lost when Remind is away for six hours: a missed reminder goes out once,
# says that it is late, and goes on with its next normal time. One API and one worker, from the
# finished image. The six hours are made by setting the stored times back. See README.md.
#
#   deploy/pods/break.sh IMAGE
set -u
source "$(dirname "$0")/test/start.sh"
now() { docker exec "$RUN-node" node -p 'Date.now()'; }
# The Node steps write what must change in the database; the programs themselves have no such rights.
change() { sql "$(docker exec "$RUN-node" cat "/tmp/$1.sql")" || die "the times could not be set back"; }
broken() { sql "SELECT count(*) || ' ' || md5(string_agg(s::text, ',' ORDER BY id)) FROM schedules s WHERE timezone = 'Mars/Olympus'"; }

migrate >"$WORK/migrate" 2>&1 || die "migrate: $(tail -5 "$WORK/migrate")"
grants
# This worker waits ten minutes before it asks a webhook again, so that the break comes first.
api 1 && (SETTINGS+=(-e REMIND_RETRY_BASE_DELAY_SECONDS=600); worker 1) || die "a copy does not start"
step break ready
step break waiting
stop "$RUN-worker-1"
docker rm -f "$RUN-worker-1" >/dev/null

# Six hours pass. The first 120 in the row are broken: more than one batch holds.
step break missed
change missed
before=$(broken)
worker 1
step break after
if [ "${before%% *}" = 120 ] && [ "$(broken)" = "$before" ]; then pass "the 120 broken reminders are as they were"; else
  fail "the broken reminders: $before, then $(broken)"
fi

# 500 were missed at once.
stop "$RUN-worker-1"
docker rm -f "$RUN-worker-1" >/dev/null
step break crowd
change crowd
start=$(now)
worker 1
( while [ ! -e "$WORK/enough" ]; do docker stats --no-stream --format '{{.MemUsage}}' "$RUN-worker-1" | cut -d/ -f1 >>"$WORK/memory"; done ) & watcher=$!
step break all "$start"
touch "$WORK/enough"; wait "$watcher"
say "highest memory of the worker meanwhile: $(sort -h "$WORK/memory" | tail -1)"
result=$(sql "SELECT count(*) || ' of ' || count(*) FILTER (WHERE status = 'delivered') FROM executions WHERE reminder_text LIKE 'many %'")
if [ "$result" = "500 of 500" ]; then pass "all 500 are saved as delivered"; else fail "saved as delivered: $result"; fi

# ready, waiting, twice the clean stop, missed, after, the broken ones, crowd, all, and what is saved
finish 10
