#!/usr/bin/env bash
# All backend tests against a finished image: a restart, a break of six hours, migrate, every API
# call, and several copies together. They run at the same time, each with its own database. It ends
# with 0 only when all of them ran and passed. See README.md.
#
#   deploy/pods/test.sh IMAGE
set -u
cd "$(dirname "$0")" || exit 1
[ -n "${1:-}" ] || { echo "usage: $0 IMAGE"; exit 2; }
docker image inspect "$1" >/dev/null 2>&1 || { echo "there is no image $1"; exit 2; }
logs=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null; wait; rm -rf "$logs"' EXIT
trap 'exit 130' INT TERM

scripts=(restart.sh break.sh migrate-test.sh backend-test.sh two-copies.sh)
running=()
for script in "${scripts[@]}"; do
  "./$script" "$1" >"$logs/$script" 2>&1 & running+=($!)
done
failed=""
for n in "${!scripts[@]}"; do
  wait "${running[$n]}" || failed="$failed ${scripts[$n]}"
  printf '\n== %s\n' "${scripts[$n]}"
  cat "$logs/${scripts[$n]}"
done
[ -z "$failed" ] || { printf '\nfailed:%s\n' "$failed"; exit 1; }
printf '\nall backend tests passed\n'
