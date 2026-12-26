/** Moving saved sign-ins from a server's SQLite file to DynamoDB: every live row, sealed as it is, and nothing twice. */
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { copy, rowsToCopy } from "../scripts/copy-refresh-state.mjs";
import { refreshStore, setRefreshStoreForTests, stateKey } from "../lib/server/refresh-store";
import { unseal } from "../lib/server/seal";
import { applyTestEnv } from "./env";

test("live rows are copied sealed, with their version, and a second run changes nothing", async () => {
  applyTestEnv();
  setRefreshStoreForTests();
  const dir = await mkdtemp(join(tmpdir(), "remind-copy-"));
  process.env.REFRESH_STATE_PATH = join(dir, "state.sqlite");
  try {
    const store = await refreshStore();
    const live = stateKey("session", "live");
    const ends = Date.now() + 86_400_000;
    assert.ok(await store.write(live, null, { session: { rt: "sar_1" } }, ends));
    assert.ok(await store.write(live, 0, { session: { rt: "sar_2" } }, ends));
    assert.ok(await store.write(stateKey("session", "over"), null, { session: { rt: "sar_old" } }, Date.now() - 1));

    const table = new Map<string, Record<string, Record<string, string>>>();
    const put = async (row: Record<string, Record<string, string>>) => {
      if (table.has(row.pk!.S!)) return false;
      table.set(row.pk!.S!, row);
      return true;
    };
    assert.deepEqual(await copy(rowsToCopy(process.env.REFRESH_STATE_PATH), put), { copied: 1, kept: 0 });
    const row = table.get(live)!;
    assert.equal(row.version!.N, "1", "the version goes along, so the next refresh replaces exactly this row");
    assert.equal(row.expires!.N, String(Math.ceil(ends / 1000)), "DynamoDB counts in seconds");
    assert.ok(!row.payload!.S!.includes("sar_2"), "never readable on the way");
    assert.deepEqual(unseal(row.payload!.S!, `refresh-state:${live}`), { session: { rt: "sar_2" } }, "and it opens with the same secret");
    assert.deepEqual(await copy(rowsToCopy(process.env.REFRESH_STATE_PATH), put), { copied: 0, kept: 1 });
  } finally {
    delete process.env.REFRESH_STATE_PATH;
    await rm(dir, { recursive: true, force: true });
  }
});
