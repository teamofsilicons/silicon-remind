#!/usr/bin/env bash
# All backend tests against a finished image: several copies together, and every API call. It ends
# with 0 only when all of them ran and passed. See README.md.
#
#   deploy/pods/test.sh IMAGE
set -u
cd "$(dirname "$0")" || exit 1
[ -n "${1:-}" ] || { echo "usage: $0 IMAGE"; exit 2; }

failed=""
for script in two-copies.sh backend-test.sh; do
  echo "== $script"
  "./$script" "$1" || failed="$failed $script"
done
[ -z "$failed" ] || { echo "failed:$failed"; exit 1; }
echo "all backend tests passed"
