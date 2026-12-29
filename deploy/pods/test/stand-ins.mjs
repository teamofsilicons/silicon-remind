// Stand-ins for everything Remind talks to: Silicon Accounts, Ting and the webhooks of Silicons.
// One plain Node file without packages. It keeps a list of every ting and webhook that arrived,
// so that the tests can count them. Only for tests: it signs a token for whoever asks.
import { createHmac, generateKeyPairSync, sign, randomUUID } from "node:crypto";
import { createServer } from "node:http";

const PORT = Number(process.env.PORT ?? 9000);
const ACCOUNTS = process.env.ACCOUNTS ?? `http://accounts.localhost:${PORT}`;
export const WEBHOOK_SECRET = "whsec_only_for_this_test_0123456789abcdef";

const { publicKey, privateKey } = generateKeyPairSync("ed25519");
const KEY = { ...publicKey.export({ format: "jwk" }), kid: "k1", alg: "EdDSA", use: "sig" };

const accounts = new Map(); // uuid -> { uuid, kind, id, custodian }
const proofs = new Map(); // proof token -> the answer of /v1/proofs/verify
const ended = new Set(); // access tokens that were signed out
let calls = []; // every ting and webhook, in the order of arrival
let asked = { introspect: 0, lookups: 0 }; // how often Remind asked Accounts
let ting = { delay: 0, away: false }; // how long Ting takes, and whether it answers at all
const lookups = new Map(); // uuid -> how often Remind asked for the account

const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const b64 = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");

function token(account, changes = {}) {
  const now = Math.floor(Date.now() / 1000);
  const claims = {
    iss: ACCOUNTS, sub: account.uuid, aud: "remind", exp: now + 1800, iat: now, nbf: now,
    jti: randomUUID(), kind: account.kind, id: account.id, mid: `remind:${account.uuid}`,
    fid: "family-1", scope: "profile", ...changes,
  };
  const unsigned = `${b64({ alg: "EdDSA", typ: "JWT", kid: "k1" })}.${b64(claims)}`;
  return `${unsigned}.${sign(null, Buffer.from(unsigned), privateKey).toString("base64url")}`;
}

function summary(account) {
  return {
    uuid: account.uuid, kind: account.kind, id: account.id, status: "active",
    ...(account.custodian ? { custodian: { uuid: account.custodian.uuid, id: account.custodian.id } } : {}),
  };
}

const notFound = [404, { error: { code: "not_found", message: "Not found" } }];
const from = (request) => request.socket.remoteAddress.replace("::ffff:", "");

/** Notes a ting or webhook, waits as long as asked, and says whether this try should fail. */
async function record(kind, name, id, request, body, { delay = 0, fail = 0 } = {}) {
  const earlier = calls.filter((call) => call.kind === kind && call.name === name && call.id === id).length;
  const call = { kind, name, id, from: from(request), arrived: Date.now(), answered: null, ok: earlier >= fail,
    request: { headers: request.headers, body: body.toString() } };
  calls.push(call);
  if (delay) await pause(delay);
  call.answered = Date.now();
  return call.ok;
}

async function answer(request, url, body) {
  const path = decodeURIComponent(url.pathname);
  const json = body.length && request.headers["content-type"]?.includes("json") ? JSON.parse(body) : {};

  // Silicon Accounts
  if (path === "/.well-known/openid-configuration") {
    return [200, {
      issuer: ACCOUNTS, authorization_endpoint: `${ACCOUNTS}/authorize`,
      token_endpoint: `${ACCOUNTS}/v1/oauth/token`, jwks_uri: `${ACCOUNTS}/.well-known/jwks.json`,
    }];
  }
  if (path === "/.well-known/jwks.json") return [200, { keys: [KEY] }];
  if (path === "/v1/oauth/introspect") {
    asked.introspect += 1;
    const token = new URLSearchParams(body.toString()).get("token") ?? json.token;
    return [200, ended.has(token) ? { active: false } : { active: true, client_id: "remind", token_type: "access_token" }];
  }
  if (path === "/v1/proofs/verify") {
    return [200, proofs.get(json.proof_token) ?? { valid: false, expires_at: null }];
  }
  if (path === "/v1/proofs/user-verification" || path === "/v1/proofs/app-verification") {
    const kind = path.endsWith("user-verification") ? "user_verification" : "app_verification";
    return [201, {
      proof_id: `prf_${randomUUID()}`, kind, proof_token: `sap_${randomUUID()}`,
      expires_at: new Date(Date.now() + 300_000).toISOString(),
    }];
  }
  const lookup = path.match(/^\/v1\/accounts\/(by-id\/)?(.+)$/);
  if (lookup) {
    const account = lookup[1] ? [...accounts.values()].find((row) => row.id === lookup[2]) : accounts.get(lookup[2]);
    if (!account) return notFound;
    asked.lookups += 1;
    lookups.set(account.uuid, (lookups.get(account.uuid) ?? 0) + 1);
    return [200, summary(account)];
  }
  const member = path.match(/^\/v1\/apps\/remind\/users\/(.+)$/);
  if (member) {
    const account = accounts.get(member[1]);
    if (!account) return notFound;
    return [200, {
      membership_id: `remind:${account.uuid}`, uuid: account.uuid, kind: account.kind, id: account.id,
      display_name: account.name, pfp_url: "https://accounts.teamofsilicons.com/v1/photos/a.png", status: "active",
      account_status: "active", source: "signin", granted_scopes: ["profile"], external_id: null,
      first_signed_in_at: null, last_signed_in_at: null,
    }];
  }

  // Ting
  if (path === "/v1/subscriptions") return [200, { app_id: json.app_id, for: json.for, active: true }];
  if (path === "/v1/apps/remind/types") return [200, { type: json.type, schema: json.schema }];
  if (path === "/v1/tings" || path === "/v1/tings/batch") {
    const many = path.endsWith("batch");
    const tings = many ? json.tings : [json];
    if (ting.away) return [503, { error: { code: "away", message: "Ting is away", hint: "Try again", retryable: true } }];
    if (many && (tings.length < 1 || tings.length > 100 || body.length > 1_048_576)) return [400, { error: { code: "invalid_request" } }];
    const results = await Promise.all(tings.map(async (one) => {
      await record("ting", one.for, one.key, request, JSON.stringify(one), { delay: ting.delay });
      return { status: 202, ting: { id: randomUUID(), status: "accepted", key: one.key } };
    }));
    return many ? [200, { results }] : [200, results[0].ting];
  }

  // The webhook of a Silicon: /hook/<name>?delay=<ms>&fail=<first tries that fail>
  if (path.startsWith("/hook/")) {
    const id = request.headers["webhook-id"];
    const same = id && id === request.headers["idempotency-key"];
    const ok = await record("hook", path.slice(6), id, request, body, {
      delay: Number(url.searchParams.get("delay") ?? 0), fail: Number(url.searchParams.get("fail") ?? 0),
    });
    return same ? [ok ? 200 : 503, { ok }] : [400, { error: "webhook-id and idempotency-key differ" }];
  }

  // For the tests themselves
  if (path === "/test/accounts") {
    for (const account of json) accounts.set(account.uuid, account);
    return [200, {}];
  }
  if (path === "/test/proof") {
    proofs.set(json.token, json.answer);
    return [200, {}];
  }
  if (path === "/test/token") return [200, { token: token(accounts.get(json.uuid), json.changes) }];
  if (path === "/test/end") {
    ended.add(json.token);
    return [200, {}];
  }
  if (path === "/test/event") {
    const raw = JSON.stringify({
      app_id: "remind", data: json.data, event_id: json.event_id, occurred_at: new Date().toISOString(),
      silicon: null, type: json.type,
    });
    const timestamp = Math.floor(Date.now() / 1000);
    const signature = createHmac("sha256", json.secret ?? WEBHOOK_SECRET).update(`${timestamp}.${raw}`).digest("hex");
    return [200, { raw, headers: {
      "content-type": "application/json", "x-accounts-timestamp": String(timestamp), "x-accounts-signature": `v1=${signature}`,
    } }];
  }
  if (path === "/test/calls") return [200, { calls, lookups: Object.fromEntries(lookups) }];
  if (path === "/test/ting") return [200, (ting = { ...ting, ...json })];
  if (path === "/test/asked") return [200, asked];
  if (path === "/test/forget") {
    calls = [];
    return [200, {}];
  }
  return notFound;
}

createServer(async (request, response) => {
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  let status = 500;
  let body = {};
  try {
    [status, body] = await answer(request, new URL(request.url, ACCOUNTS), Buffer.concat(chunks));
  } catch (error) {
    console.error(request.method, request.url, error);
  }
  if (status === 404) console.error("not known here:", request.method, request.url);
  response.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(body));
}).listen(PORT, () => console.log("stand-ins ready"));
