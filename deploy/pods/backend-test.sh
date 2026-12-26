#!/usr/bin/env bash
# The complete backend test, with the finished image: every API call of openapi.yaml in four ways,
# the events of Silicon Accounts, the health addresses and the timed work. See README.md.
#
#   deploy/pods/backend-test.sh                     # builds the image first
#   IMAGE=silicon-remind:pod deploy/pods/backend-test.sh
set -u
source "$(dirname "$0")/test/start.sh"

migrate "$IMAGE" >"$WORK/migrate" 2>&1 || die "migrate: $(tail -5 "$WORK/migrate")"
grants
copies
step backend api
step backend timers

[ "$FAILED" = 0 ] && say "all steps passed" || { say "some steps failed"; exit 1; }
