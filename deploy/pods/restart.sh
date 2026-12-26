#!/usr/bin/env bash
# The proof that a restart loses nothing and repeats nothing, with one API and one worker, from the
# finished image. Every new copy starts with nothing kept. See README.md for what each step checks.
#
#   deploy/pods/restart.sh IMAGE
set -u
source "$(dirname "$0")/test/start.sh"
now() { docker exec "$RUN-node" node -p 'Date.now()'; }
gone() { docker rm -f "$RUN-$1" >/dev/null; }

migrate >"$WORK/migrate" 2>&1 || die "migrate: $(tail -5 "$WORK/migrate")"
grants
api 1 && worker 1 || die "a copy does not start"
step restart ready

# A clean stop in the middle of a delivery round, as at every update.
step restart begin stop
start=$(now)
stop "$RUN-worker-1"
gone worker-1; worker 1
step restart end stop "$start" "$(now)"

# The program or its machine is gone in one moment, also in the middle of a round.
step restart begin kill
start=$(now)
docker kill "$RUN-worker-1" >/dev/null
end=$(now)
gone worker-1; worker 1
step restart end kill "$start" "$end"

# Reminders become due while there is no worker at all.
gone worker-1
step restart alone
worker 1
step restart late

# The API is gone in the middle of saving new reminders.
docker exec "$RUN-node" node /test/restart.mjs save & busy=$!
until docker exec "$RUN-node" test -e /tmp/busy || ! kill -0 "$busy" 2>/dev/null; do sleep 0.1; done
docker kill "$RUN-api-1" >/dev/null
docker exec "$RUN-node" touch /tmp/killed
gone api-1; api 1
if wait "$busy"; then PASSED=$((PASSED + 1)); else FAILED=$((FAILED + 1)); fi

# ready, twice begin and end, the clean stop, alone, late and save
finish 9
