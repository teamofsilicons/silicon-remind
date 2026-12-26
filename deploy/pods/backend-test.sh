#!/usr/bin/env bash
# The complete backend test, with the finished image: every API call of openapi.yaml in four ways,
# the events of Silicon Accounts, the health addresses, every time zone and the timed work. See
# README.md.
#
#   deploy/pods/backend-test.sh IMAGE
set -u
source "$(dirname "$0")/test/start.sh"
SETTINGS+=("${SHORT[@]}")

migrate >"$WORK/migrate" 2>&1 || die "migrate: $(tail -5 "$WORK/migrate")"
grants
copies
step backend api
step backend zones
step backend timers

finish 4
