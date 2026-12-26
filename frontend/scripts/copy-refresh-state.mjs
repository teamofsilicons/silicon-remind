#!/usr/bin/env node
/**
 * Copies the saved browser sign-ins from a server's SQLite file to the DynamoDB table the site uses on Vercel, so that
 * nobody has to sign in again when the site moves.
 *
 *   node scripts/copy-refresh-state.mjs --from /path/state.sqlite --table NAME --region REGION [--write]
 *
 * Without --write it only counts. Stop the old site first: a sign-in that is refreshed after its row was copied would
 * leave the copy behind. The rows stay sealed: they are copied as they are, so the new site needs the same
 * SESSION_SECRET and the same APP_ID. The file is opened read-only and never changed, and a row the table already has is
 * left alone, so the copy can run again. AWS credentials come from the environment, as for the AWS command line.
 */
import { existsSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

/** The rows still worth copying, in the table's shape (its expiry is in seconds, for DynamoDB's own clean-up). */
export function* rowsToCopy(path, now = Date.now()) {
  const db = new DatabaseSync(path, { readOnly: true });
  try {
    for (const row of db.prepare("SELECT pk, version, payload, expires FROM refresh_state WHERE expires > ? ORDER BY pk").iterate(now)) {
      yield { pk: { S: String(row.pk) }, version: { N: String(row.version) }, payload: { S: String(row.payload) }, expires: { N: String(Math.ceil(Number(row.expires) / 1000)) } };
    }
  } finally {
    db.close();
  }
}

/** Sends each row with `put`, which answers false for one the table already has. */
export async function copy(rows, put) {
  const done = { copied: 0, kept: 0 };
  for (const row of rows) done[(await put(row)) ? "copied" : "kept"] += 1;
  return done;
}

async function main() {
  const { values } = parseArgs({ options: { from: { type: "string" }, table: { type: "string" }, region: { type: "string" }, write: { type: "boolean", default: false } } });
  if (!values.from || !values.table || !values.region) throw new Error("Give --from <state.sqlite>, --table and --region.");
  if (!existsSync(values.from)) throw new Error(`There is no file at ${values.from}.`);
  if (!values.write) {
    const count = [...rowsToCopy(values.from)].length;
    console.log(`${count} saved sign-in rows would be copied to ${values.table} in ${values.region}. Nothing was written; add --write to copy them.`);
    return;
  }
  const { DynamoDBClient, PutItemCommand } = await import("@aws-sdk/client-dynamodb");
  const client = new DynamoDBClient({ region: values.region, maxAttempts: 5 });
  const result = await copy(rowsToCopy(values.from), async Item => {
    try {
      await client.send(new PutItemCommand({ TableName: values.table, Item, ConditionExpression: "attribute_not_exists(pk)" }));
      return true;
    } catch (error) {
      if (error?.name === "ConditionalCheckFailedException") return false;
      throw error;
    }
  });
  console.log(`Copied ${result.copied} rows to ${values.table}; ${result.kept} were there already and were left alone.`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(error => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
