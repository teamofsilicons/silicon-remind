#!/usr/bin/env bash
# Puts the results of a log onto the page of a GitHub run: what passed as a notice, and why
# something failed as an error, so that nobody has to open the log.
#
#   deploy/pods/results.sh LOG TITLE
set -u
[ -s "$1" ] || { echo "::error title=$2::nothing ran"; exit 0; }
# GitHub shows about 4000 characters of each.
show() { # KIND TITLE
  local text
  text=$(cut -c1-500 | sed 's/%/%25/g' | awk '{ printf "%s%%0A", $0 }' | cut -c1-3900)
  [ -z "$text" ] || echo "::$1 title=$2::$text"
}
plain() { sed 's/\x1b\[[0-9;]*m//g' "$1"; }
rust=$(plain "$1" | awk '/^test result/ { ok += $4; bad += $6 } END { if (ok + bad) printf "%d passed, %d failed", ok, bad }')
[ -z "$rust" ] || echo "$rust" | show notice "$2"
# One notice for each script of test.sh.
for script in $(plain "$1" | sed -n 's/^== //p'); do
  plain "$1" | awk -v name="$script" '/^== / { on = ($2 == name) } on' | grep -E '^(PASS|image:|memory|highest|most|all |  [a-z])' | show notice "$script"
done
plain "$1" | grep -E '^(FAIL|failed:|test .* FAILED|error)|panicked at' | head -30 | show error "$2: what failed"
# The last lines, and the lines after each compiler error or panic.
if plain "$1" | grep -qE '^(FAIL|failed:|test .* FAILED|error)|panicked at|^Diff in'; then
  plain "$1" | grep -E -A12 '^(error(\[|:)|Diff in)|panicked at' | head -60 | show error "$2: details"
  plain "$1" | tail -30 | show error "$2: last lines"
fi
