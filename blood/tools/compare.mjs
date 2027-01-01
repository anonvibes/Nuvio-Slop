// Runs the Blood engine and the Rust engine side by side on throwaway folders, each against its own
// stand-in Nuvio server, sends both the same calls and reports where the answers differ.
//
//   node blood/tools/compare.mjs [--blood path/to/nuvio.exe] [--rust path/to/nuvio-backend.exe]
//                                [--verbose] [--only prefix]
//
// Practice mode only: real mode and test-account mode are removed from the environment.

import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, mkdirSync, rmSync, readdirSync, readFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { randomBytes } from "node:crypto";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..", "..");
const args = process.argv.slice(2);
const option = (name, fallback) => {
  const at = args.indexOf(name);
  return at >= 0 ? args[at + 1] : fallback;
};
const verbose = args.includes("--verbose");
const bloodExe = resolve(option("--blood", join(root, "blood", "nuvio.exe")));
const rustExe = resolve(option("--rust", join(root, "engine-rs", "target", "quick", "nuvio-backend.exe")));

// ---- the stand-in Nuvio server ----------------------------------------------------------------

const profileRow = (index, name, extra = {}) => ({
  id: `p${index}`, user_id: "user-1", profile_index: index, name, avatar_color_hex: "#1E88E5",
  avatar_id: null, avatar_url: null, profile_background_id: null, profile_background_url: null,
  uses_primary_addons: false, addon_sync_profile_id: null, kids_enabled: false, kids_max_rating: "G",
  kids_service_url: null, kids_config_id: null, uses_primary_plugins: false, primary_addons_allowlist: null,
  pin_enabled: false, pin_locked_until: null, created_at: "2026-01-01T00:00:00Z", updated_at: "2026-01-01T00:00:00Z",
  ...extra,
});

function standIn() {
  const profiles = [profileRow(1, "Main"), profileRow(2, "Locked", { pin_enabled: true })];
  const unhandled = new Set();
  const kids = { on: false };
  const user = { id: "user-1", email: "a@example.test", aud: "authenticated", role: "authenticated" };
  const session = () => ({
    access_token: "stand-in-access", refresh_token: "stand-in-refresh", token_type: "bearer",
    expires_in: 3600, user,
  });
  let origin = "";
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      const url = new URL(req.url, "http://stand.in");
      let input = {};
      try { input = body ? JSON.parse(body) : {}; } catch {}
      const send = (status, value) => {
        const text = value === undefined ? "" : JSON.stringify(value);
        res.writeHead(status, { "content-type": "application/json" });
        res.end(text);
      };
      const path = url.pathname;
      if (path.startsWith("/kids-config/")) {
        const items = (input.items ?? []).map((i) => ({ type: i.type, id: i.id, allowed: i.id !== "tt3" }));
        return send(200, { items });
      }
      if (path === "/auth/v1/token" || path === "/auth/v1/signup") {
        if (input.password === "wrong") return send(400, { error: "invalid_grant", error_description: "Invalid login credentials" });
        return send(200, session());
      }
      if (path === "/auth/v1/user") return send(200, user);
      if (path === "/auth/v1/logout") return send(204);
      const rpc = path.match(/^\/rest\/v1\/rpc\/(.+)$/)?.[1];
      switch (rpc) {
        case "sync_pull_profiles":
          // Profile 2 doubles as a Kids profile once the scenario asks for it.
          if (kids.on) Object.assign(profiles.find((p) => p.profile_index === 2), {
            kids_enabled: true, kids_max_rating: "PG", kids_service_url: origin, kids_config_id: "kids-config", pin_enabled: false,
          });
          return send(200, profiles);
        case "sync_push_profiles": {
          const next = input.p_profiles.map((p) => {
            const old = profiles.find((o) => o.profile_index === p.profile_index);
            return { ...profileRow(p.profile_index, p.name), ...old, ...p };
          });
          profiles.splice(0, profiles.length, ...next);
          return send(200, null);
        }
        case "sync_delete_profile_data": {
          const at = profiles.findIndex((p) => p.profile_index === input.p_profile_id);
          if (at >= 0) profiles.splice(at, 1);
          return send(200, null);
        }
        case "verify_profile_pin":
          return send(200, [input.p_pin === "1234"
            ? { unlocked: true, retry_after_seconds: 0 }
            : { unlocked: false, retry_after_seconds: 0, message: "Incorrect PIN" }]);
        case "get_avatar_catalog":
          return send(200, [{ id: "av1", display_name: "One", storage_path: "one.png", category: "character", sort_order: 1, is_active: true, bg_color: "#112233" }]);
        case "get_member_profile_background_catalog":
        case "get_member_profile_avatar_catalog":
        case "get_my_member_access":
        case "get_my_membership_overview":
          return send(200, []);
        default:
          unhandled.add(`${req.method} ${path}`);
          return send(200, []);
      }
    });
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => {
    origin = `http://127.0.0.1:${server.address().port}`;
    done({ server, unhandled, kids, port: server.address().port });
  }));
}

// ---- one engine -------------------------------------------------------------------------------

async function startEngine(name, exe) {
  const stub = await standIn();
  const folder = mkdtempSync(join(tmpdir(), `nuvio-compare-${name}-`));
  mkdirSync(join(folder, "data"));
  mkdirSync(join(folder, "cache"));
  const env = { ...process.env };
  delete env.NUVIO_ENGINE_REAL;
  delete env.NUVIO_ENGINE_TEST_ACCOUNT;
  env.NUVIO_ENGINE_DATA_DIR = join(folder, "data").replaceAll("\\", "/");
  env.NUVIO_ENGINE_CACHE_DIR = join(folder, "cache").replaceAll("\\", "/");
  env.NUVIO_ENGINE_SUPABASE_URL = `http://127.0.0.1:${stub.port}`;
  env.NUVIO_ENGINE_SUPABASE_ANON_KEY = "stand-in-key";
  const token = randomBytes(24).toString("hex");
  const child = spawn(exe, [], { env, cwd: folder, stdio: ["pipe", "pipe", "pipe"] });
  let log = "";
  child.stderr.on("data", (d) => (log += d));
  const ready = new Promise((done, failed) => {
    let out = "";
    child.stdout.on("data", (d) => {
      out += d;
      const line = out.match(/NUVIO_BRIDGE_READY (\{.*\})/);
      if (line) done(JSON.parse(line[1]));
    });
    child.on("exit", (code) => failed(new Error(`${name} exited with ${code}: ${log}`)));
    setTimeout(() => failed(new Error(`${name} did not start: ${log}`)), 20000);
  });
  child.stdin.write(token + "\n");
  const { port } = await ready;
  const engine = { name, child, folder, stub, port, token, epoch: 1, events: [], dead: false, log: () => log };
  child.on("exit", () => (engine.dead = true));
  engine.socket = new WebSocket(`ws://127.0.0.1:${port}/events`, { headers: { Authorization: `Bearer ${token}` } });
  engine.socket.onmessage = (m) => engine.events.push(JSON.parse(m.data));
  await new Promise((done) => {
    engine.socket.onopen = done;
    engine.socket.onerror = done;
  });
  return engine;
}

let callNumber = 0;
async function rpc(engine, method, params = {}) {
  if (engine.dead) return { status: 0, text: "engine stopped", body: { error: { code: "dead" } } };
  const id = `c${++callNumber}`;
  try {
    const reply = await fetch(`http://127.0.0.1:${engine.port}/rpc`, {
      method: "POST",
      headers: { Authorization: `Bearer ${engine.token}`, "content-type": "application/json" },
      body: JSON.stringify({ id, method, params, epoch: engine.epoch }),
      signal: AbortSignal.timeout(30000),
    });
    const text = await reply.text();
    const body = JSON.parse(text);
    if (typeof body.epoch === "number") engine.epoch = body.epoch;
    return { status: reply.status, text, body };
  } catch (error) {
    return { status: 0, text: String(error), body: { error: { code: "transport", message: String(error) } } };
  }
}

const pause = (ms) => new Promise((done) => setTimeout(done, ms));

async function settle(engine, want) {
  for (let i = 0; i < 100; i++) {
    const reply = await rpc(engine, "session.snapshot");
    const status = reply.body.result?.status;
    if (status && status !== "loading" && (!want || status === want)) return;
    await pause(100);
  }
}

// ---- comparing --------------------------------------------------------------------------------

function differences(a, b, path = "", found = []) {
  if (found.length > 12) return found;
  if (a === b) return found;
  if (a && b && typeof a === "object" && typeof b === "object" && Array.isArray(a) === Array.isArray(b)) {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      differences(a[key], b[key], path ? `${path}.${key}` : key, found);
    }
    return found;
  }
  const show = (v) => (v === undefined ? "(absent)" : JSON.stringify(v).slice(0, 80));
  found.push(`${path}: rust=${show(a)} blood=${show(b)}`);
  return found;
}

/** The parts of a reply that are meant to be the same: not the epoch or the request id. */
const core = (reply) => ({ status: reply.status, result: reply.body.result, error: reply.body.error });
const bytes = (reply) => reply.text.replace(/"id":"c\d+"/, '"id":""').replace(/"epoch":\d+/, '"epoch":0');

const results = [];
const eventNotes = new Map();
const missingReply = (reply) => /^Unknown method:/.test(reply.body.error?.message ?? "");
function judge(label, method, rust, blood) {
  const found = differences(core(rust), core(blood));
  const missing = /^Unknown method:/.test(blood.body.error?.message ?? "");
  const verdict = missing ? "missing" : found.length === 0 ? (bytes(rust) === bytes(blood) ? "same bytes" : "same values") : "DIFFERENT";
  results.push({ label, method, verdict, found, rust, blood });
}

// ---- the calls ----------------------------------------------------------------------------------

const steps = [
  { settle: true },
  ["session.snapshot"], ["profiles.snapshot"], ["authOptions.snapshot"], ["about.snapshot"], ["advanced.snapshot"],
  ["playbackSettings.snapshot"],
  ["session.signIn", { email: "a@example.test", password: "wrong" }],
  ["session.signIn", { email: "a@example.test" }],
  ["session.signIn", { email: "a@example.test", password: "right" }, "quiet"],
  { settle: "signedIn" },
  ["session.snapshot"], ["profiles.snapshot"],
  ["profiles.select", { id: 5 }], ["profiles.select", { id: 2 }], ["profiles.select", { id: 2, pin: "0000" }],
  ["profiles.select", { id: 2, pin: "1234" }], ["session.snapshot"], ["profiles.select", { id: 1 }],
  ["profiles.rememberLast.set", { enabled: true }], ["profiles.rememberLast.set", { enabled: "yes" }],
  ["profiles.create", { name: "Third", avatarColorHex: "#000000" }],
  ["profiles.create", { name: "" }],
  ["profiles.update", { id: 3, name: "Renamed" }],
  ["profiles.update", { id: 3, avatarId: "nope" }],
  ["profiles.pin.verify", { id: 2, pin: "1234" }], ["profiles.pin.verify", { id: 2, pin: "9999" }],
  ["profiles.pin.verify", { id: 2, pin: "12" }], ["profiles.delete", { id: 3 }], ["profiles.delete", { id: 6 }],
  ["advanced.setDiscordPresence", { enabled: false }], ["advanced.setControllerSounds", { enabled: false }],
  ["about.setLanguage", { language: "fr" }], ["about.setLanguage", { language: "xx" }],
  ["about.refreshMembership"], ["about.refreshCommunity", { kind: "nonsense" }],
  ["authOptions.resetDiscovery"], ["authOptions.discoverServer", {}],
  ["app.visibility", { visible: true }],
  ["session.signOut"], ["session.snapshot"],
  ["session.guest"], { settle: "signedIn" }, ["session.snapshot"],
  ["profiles.create", { name: "Guest one" }], ["profiles.select", { id: 1 }], ["profiles.snapshot"],
  ["playbackSettings.snapshot"],
  // Everything else that is wired, including the refusals.
  ["settings.snapshot"], ["appearance.snapshot"],
  ["appearance.setTheme", { theme: "ocean" }], ["appearance.setTheme", { theme: "nope" }], ["appearance.setTheme", {}],
  ["appearance.setCustomTheme", { colors: ["#112233", "#AABBCC", "#FF8800"] }], ["appearance.setCustomTheme", { colors: ["x"] }],
  ["appearance.setAmoled", { enabled: false }], ["appearance.setAmoled", { enabled: "maybe" }],
  ["appearance.setNavigationLayout", { layout: "Sidebar" }], ["appearance.setNavigationLayout", { layout: "Left" }],
  ["appearance.setNavBarStyle", { style: "compact" }], ["appearance.setNavBarStyle", { style: "round" }],
  ["appearance.setNavBarGlow", { enabled: false }], ["appearance.setAppIcon", { icon: "emerald" }], ["appearance.setAppIcon", { icon: "pink" }],
  ["posters.setPattern", { pattern: "  https://example.test/{imdb}  " }], ["posters.clearPattern"],
  ["posters.setScreenEnabled", { screen: "home", enabled: false }], ["posters.setScreenEnabled", { screen: "attic", enabled: false }],
  ["posters.setCardStyle", { widthDp: 150, hideLabelsEnabled: true }], ["posters.setCardStyle", { animatedArtworkMode: "Sometimes" }],
  ["posters.setCardDepth", { enabled: true, edgeStrength: 500 }],
  ["homePreferences.setHeroEnabled", { enabled: false }], ["homePreferences.setShowCatalogType", { enabled: false }],
  ["homePreferences.setHideUnreleasedContent", { enabled: true }], ["homePreferences.setFollowAddonsOrder", { enabled: true }],
  ["homePreferences.reset"],
  ["continueWatching.setVisible", { enabled: false }], ["continueWatching.setStyle", { style: "wide" }],
  ["continueWatching.setSortMode", { sortMode: "split_upcoming" }], ["continueWatching.setClickAction", { clickAction: "details" }],
  ["continueWatching.setClickAction", { clickAction: "explode" }], ["continueWatching.setBlurNextUp", { enabled: true }],
  ["dataSaver.snapshot"], ["dataSaver.setEnabled", { enabled: true }], ["dataSaver.setDataUse", { preset: "high" }],
  ["dataSaver.setTargetKbps", { tier: "uhd_4k", kbps: 999999 }], ["dataSaver.setTargetKbps", { tier: "sd", kbps: 5 }],
  ["dataSaver.setMaxResolution", { tier: "hd_720" }], ["dataSaver.setSourceAllowed", { source: "bluray", allowed: true }],
  ["dataSaver.setMaxSizeBytes", { bytes: 5 }], ["dataSaver.setShowUnknownSize", { enabled: true }], ["dataSaver.reset"],
  ["search.historySnapshot"], ["search.historyRecord", { query: "dune" }], ["search.historyUse", { query: " arrival " }],
  ["search.historyRemove", { query: "dune" }], ["search.historyEnabled", { enabled: false }], ["search.historyRecord", {}],
  ["library.snapshot"], ["library.extras"], ["library.setSort", { sort: "nope" }], ["library.remove", {}],
  ["watched.snapshot"], ["watched.setSort", { sort: "title_asc" }], ["watched.loadMore"],
  ["downloads.snapshot"], ["downloads.pause", { id: "none" }], ["downloads.filter.setMaxSizeBytes", { bytes: -1 }],
  ["downloads.filter.setDataUse", { preset: "low" }], ["downloads.filter.reset"],
  ["addons.snapshot"], ["addons.toggle", {}], ["home.snapshot"], { wait: 30000 }, ["home.snapshot"],
  ["tmdb.snapshot"], ["debrid.snapshot"], ["simkl.snapshot"], ["trackingSettings.snapshot"], ["trackingSettings.set", {}],
  // A setting changed on one profile must not follow to another.
  ["profiles.select", { id: 2, pin: "1234" }], ["continueWatching.setStyle", { style: "poster" }], ["appearance.setTheme", { theme: "rose" }],
  ["profiles.select", { id: 1 }], ["appearance.snapshot"], ["settings.snapshot"], ["library.snapshot"],
  // The same profile as a Kids profile.
  ["session.signOut"], { kids: true },
  ["session.signIn", { email: "a@example.test", password: "right" }, "quiet"], { settle: "signedIn" }, { wait: 5000 },
  ["profiles.select", { id: 2, pin: "1234" }], { wait: 1500 },
  ["home.snapshot"], ["library.snapshot"], ["search.historySnapshot"],
  ["details.load", { type: "movie", id: "tt3" }], ["library.remove", { type: "movie", id: "tt3" }],
  ["details.load", { type: "movie" }],
  ["nonsense.method"],
];

/** Every method name the Rust engine registers, read from its source. */
function rustMethods() {
  const names = new Set();
  const areas = "session|profiles|authOptions|about|advanced|home|addons|library|settings|search|details|streams|playback|random|app|posters|downloads|cloud|collections|catalog|discover|homeExtras|homePreferences|continueWatching|appearance|dataSaver|party|servers|plugins|debrid|tmdb|mdblist|simkl|trackingSettings|watched|calendar|playbackSettings|metadataSettings|trailers";
  const pattern = new RegExp(`"((?:${areas})\\.[a-zA-Z]+(?:\\.[a-zA-Z]+)*)"`, "g");
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (name.endsWith(".rs") && !name.includes("test")) {
        const source = readFileSync(path, "utf8").split("#[cfg(test)]")[0];
        for (const match of source.matchAll(pattern)) names.add(match[1]);
      }
    }
  };
  walk(join(root, "engine-rs", "src"));
  return [...names].sort();
}

// ---- running ------------------------------------------------------------------------------------

const engines = [await startEngine("rust", rustExe), await startEngine("blood", bloodExe)];
const [rust, blood] = engines;
try {
  await pause(1500);
  const firstTopics = engines.map((e) => Object.fromEntries(e.events.slice().reverse().map((x) => [x.topic, x.data])));
  for (const step of steps) {
    if (step.kids) { for (const engine of engines) engine.stub.kids.on = true; continue; }
    if (step.wait) { await pause(step.wait); continue; }
    if (!Array.isArray(step)) {
      for (const engine of engines) await settle(engine, typeof step.settle === "string" ? step.settle : undefined);
      continue;
    }
    const [method, params, quiet] = step;
    const marks = engines.map((e) => e.events.length);
    const a = await rpc(rust, method, params);
    const b = await rpc(blood, method, params);
    // "quiet": the reply is taken mid-way through background work, so only note a missing method.
    if (!quiet) judge(`${method} ${JSON.stringify(params ?? {})}`, method, a, b);
    await pause(250);
    // The last data each topic was sent after this step.
    if (!quiet && !missingReply(b)) {
      const [sentRust, sentBlood] = engines.map((e, i) => Object.fromEntries(e.events.slice(marks[i]).map((x) => [x.topic, x.data])));
      for (const topic of new Set([...Object.keys(sentRust), ...Object.keys(sentBlood)])) {
        const kind = sentBlood[topic] === undefined ? "not sent by blood" : sentRust[topic] === undefined ? "only blood"
          : differences(sentRust[topic], sentBlood[topic]).length ? "different" : "";
        if (!kind) continue;
        const key = `${topic}: ${kind}`;
        if (!eventNotes.has(key)) eventNotes.set(key, { after: method, found: kind === "different" ? differences(sentRust[topic], sentBlood[topic]).slice(0, 3) : [] });
      }
    }
  }

  console.log("== Calls ==");
  for (const r of results) {
    console.log(`${r.verdict.padEnd(11)} ${r.label}`);
    if (r.verdict === "DIFFERENT" || (verbose && r.verdict !== "same bytes")) {
      for (const line of r.found) console.log(`              ${line}`);
    }
  }

  console.log("\n== First data sent to a new screen ==");
  const topics = new Set([...Object.keys(firstTopics[0]), ...Object.keys(firstTopics[1])]);
  for (const topic of topics) {
    const [a, b] = [firstTopics[0][topic], firstTopics[1][topic]];
    const verdict = b === undefined ? "missing" : a === undefined ? "only blood" : differences(a, b).length ? "DIFFERENT" : "same";
    console.log(`${verdict.padEnd(11)} ${topic}`);
    if (verdict === "DIFFERENT") for (const line of differences(a, b)) console.log(`              ${line}`);
  }

  console.log("\n== Updates sent after calls (first time each kind of difference appears) ==");
  for (const [key, note] of eventNotes) {
    console.log(`${key}  (after ${note.after})`);
    for (const line of note.found) console.log(`              ${line}`);
  }

  // Which of the Rust method names the Blood sources know at all. Read, never called.
  const bloodNames = new Set();
  const scan = (dir) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) scan(path);
      else if (name.endsWith(".blood") && !name.includes("_tests")) {
        for (const m of readFileSync(path, "utf8").matchAll(/"([a-zA-Z]+(?:\.[a-zA-Z]+)+)"/g)) bloodNames.add(m[1]);
      }
    }
  };
  scan(join(root, "blood", "engine"));
  const notMethods = new Set(["catalog.nuvio.tv", "party.css", "party.js", "search.history"]);
  const names = rustMethods().filter((m) => !notMethods.has(m));
  const unknown = names.filter((m) => !bloodNames.has(m));
  const compared = new Set(results.filter((r) => r.verdict !== "missing").map((r) => r.method));
  const uncompared = names.filter((m) => bloodNames.has(m) && !compared.has(m));
  console.log(`\n== Methods == Blood has ${names.length - unknown.length} of ${names.length} Rust method names; ${compared.size} compared above`);
  console.log("has, not compared:", uncompared.join(" "));
  console.log("missing:", unknown.join(" "));
  const count = (v) => results.filter((r) => r.verdict === v).length;
  console.log(`\ncalls: ${count("same bytes")} same bytes, ${count("same values")} same values, ${count("DIFFERENT")} different, ${count("missing")} missing`);
  for (const engine of engines) {
    if (engine.stub.unhandled.size) console.log(`${engine.name} asked the stand-in server for: ${[...engine.stub.unhandled].join(", ")}`);
    if (engine.dead) console.log(`!! ${engine.name} stopped. Its log:\n${engine.log()}`);
    else if (verbose) console.log(`-- ${engine.name} log --\n${engine.log()}`);
  }
} finally {
  for (const engine of engines) {
    engine.socket.close();
    engine.child.kill();
    engine.stub.server.close();
  }
  await pause(500);
  for (const engine of engines) {
    try { rmSync(engine.folder, { recursive: true, force: true }); } catch {}
  }
}
process.exit(0);
