#!/usr/bin/env bash
# The proof that `migrate` works on an empty database, and that it loses and changes nothing in a
# full one of version 0.7.2, on PostgreSQL 18 and on 17, where the live records still are.
#
#   deploy/pods/migrate-test.sh IMAGE
set -u
source "$(dirname "$0")/test/start.sh"
ENVIRONMENT=0192f0c1-2d3e-7a4b-8c5d-6e7f80910111
SCHEMA=remind_test_${ENVIRONMENT//-/}

# The tables of 0.7.2, made from its own files as its own migrate did.
old_tables() { # CONTAINER DATABASE USER SCHEMA FOLDER LAST
  local file name version
  {
    echo "CREATE SCHEMA IF NOT EXISTS $4; SET search_path TO $4;"
    echo "CREATE TABLE _sqlx_migrations (version bigint PRIMARY KEY, description text NOT NULL, installed_on timestamptz NOT NULL DEFAULT now(), success boolean NOT NULL, checksum bytea NOT NULL, execution_time bigint NOT NULL);"
    for file in "$ROOT/$5"/*.sql; do
      name=$(basename "$file" .sql); version=$((10#${name%%_*}))
      [ "$version" -le "$6" ] || continue
      echo "BEGIN;"; cat "$file"; echo
      echo "INSERT INTO _sqlx_migrations VALUES ($version, '$(echo "${name#*_}" | tr _ ' ')', now(), true, '\\x$(openssl dgst -sha384 -r "$file" | cut -d' ' -f1)', 0); COMMIT;"
    done
  } | docker exec -i "$1" psql -X -q -v ON_ERROR_STOP=1 -U "$3" -d "$2" >"$WORK/tables" 2>&1 || die "no tables of 0.7.2: $(tail -3 "$WORK/tables")"
}
records() { # CONTAINER DATABASE SCHEMA FILE
  { echo "SET search_path TO $3;"; cat "$HERE/test/$4"; } |
    docker exec -i "$1" psql -X -q -1 -v ON_ERROR_STOP=1 -v environment="$ENVIRONMENT" -U postgres -d "$2" >"$WORK/records" 2>&1 || die "no records: $(tail -3 "$WORK/records")"
}
# One line for every table: how many rows it has, and a fingerprint of all of them. The question is
# made from the columns of the old version and asked again after migrate.
question() { # CONTAINER DATABASE
  sql "SELECT string_agg(format('SELECT %L, count(*), md5(string_agg(r::text, chr(10) ORDER BY r::text)) FROM (SELECT %s FROM %I.%I) r', table_schema || '.' || table_name, columns, table_schema, table_name), ' UNION ALL ' ORDER BY table_schema, table_name) || ' ORDER BY 1'
       FROM (SELECT table_schema, table_name, string_agg(quote_ident(column_name), ', ' ORDER BY ordinal_position) AS columns
             FROM information_schema.columns WHERE table_schema NOT IN ('pg_catalog', 'information_schema') AND table_name <> '_sqlx_migrations' GROUP BY 1, 2) t" "$2" "$1"
}

if migrate >"$WORK/migrate" 2>&1 && migrate >>"$WORK/migrate" 2>&1; then
  grants
  pass "an empty database of PostgreSQL 18, twice"
else
  fail "an empty database: $(tail -5 "$WORK/migrate")"
fi

for version in 18 17; do
  name=$RUN-full$version
  folder=/var/lib/postgresql; [ "$version" = 18 ] || folder=/var/lib/postgresql/data
  database "$name" "full$version" "postgres:$version-alpine" "$folder"
  old_tables "$name" remind remind_owner public migrations 14
  old_tables "$name" remind_testing remind_testing public testing/migrations 999
  old_tables "$name" remind_testing remind_testing "$SCHEMA" migrations 14
  records "$name" remind public records-0.7.2.sql
  records "$name" remind_testing "$SCHEMA" records-0.7.2.sql
  records "$name" remind_testing public environment-0.7.2.sql
  for database in remind remind_testing; do
    question "$name" "$database" >"$WORK/question-$database"
    sql "$(cat "$WORK/question-$database")" "$database" "$name" >"$WORK/before-$database"
  done
  cat "$WORK"/before-* >"$WORK/before"
  if empty=$(grep '|0|' "$WORK/before") || [ "$(wc -l <"$WORK/before")" -lt 40 ]; then die "tables without records prove nothing: $empty"; fi
  if migrate "full$version" >"$WORK/migrate" 2>&1 && migrate "full$version" >>"$WORK/migrate" 2>&1; then
    for database in remind remind_testing; do sql "$(cat "$WORK/question-$database")" "$database" "$name"; done >"$WORK/after"
    new=$(sql "SELECT count(*) FROM _sqlx_migrations WHERE success AND version > 14" remind "$name")+$(sql "SELECT count(*) FROM $SCHEMA._sqlx_migrations WHERE success AND version > 14" remind_testing "$name")
    if changed=$(diff "$WORK/before" "$WORK/after") && [ "$new" = "${new%+*}+${new%+*}" ] && [ "${new%+*}" -ge 1 ]; then
      pass "PostgreSQL $version with records of 0.7.2: $(awk -F'|' '{ n += $2 } END { print n }' "$WORK/before") rows in $(wc -l <"$WORK/before" | tr -d ' ') tables, none lost or changed"
    else
      fail "PostgreSQL $version with records of 0.7.2, $new new versions: $changed"
    fi
  else
    fail "PostgreSQL $version with records of 0.7.2: $(tail -5 "$WORK/migrate")"
  fi
done

finish 3
