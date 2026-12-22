#!/usr/bin/env node
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

import { CONTROL_PROTOCOL, RUN_MARKER, SMOKE_PAGE, SOCKET_NAME, captureX11Frame, clickX11, displayLaunch, findPage, latestViewport, markedEnvirons, pagePressAway, resolveAppLayout, seedSession, statusReady, tryConnectUnix, unpackPackage, watchProcessFamily, xDisplayOf } from "../linux/smoke-gpui.mjs";
import { build, recorderEnv } from "../ci/tripwire.mjs";
import { isIdle, lineOf } from "../lib/tripwire-list.mjs";
import { RECORDER, Namer, namedWaits, readTripwire, recordings } from "../lib/tripwire.mjs";
import { readTable } from "./services.mjs";
import { SilentServices, socketOf, startPrivateBus } from "./silent-bus.mjs";

const USAGE = `usage: node scripts/freeze/stall-app.mjs (--app DIR | --package FILE) --out DIR [--service ID]... [--each]

Starts the packaged Linux app while services from scripts/freeze/services.json take every question and never answer,
clicks its page while they are still silent, and only then lets them answer. No check is a time.

  PASS      the click was handled first, and every wait of the main thread is accounted for
  FAIL      the click wasn't handled first, or the main thread waited on a silent bus
  UNPROVEN  nothing was asked, or the main thread waited for another thread and nobody has reviewed that wait: that
            thread may be the one stuck on the bus. Review it in the code, then list it in reviewed-waits.json with why
            it can't depend on a service

  --service ID     silence this service (repeatable; default: every service with a stand-in)
  --each           after the run with all of them silent, one run for each service that was asked something in it
  --symbols DIR    unpacked release symbols, to name the stacks (repeatable)
  --give-up SECS   end a step that never happens after this long (default 120)
  --no-sandbox     pass --no-sandbox to Ardia`;

const tick = () => new Promise((done) => setTimeout(done, 100));

const THREAD_WAITS = new Set(["condition", "semaphore", "join", "lock", "poll", "sleep", "pipe"]);
const ONLY_THE_X_SERVER = /^socket:@?[^\s]*\.X11-unix\/X\d+$/;
const SHOWN = { pass: "PASS", fail: "FAIL", unproven: "UNPROVEN" };

export function sortWaits(waits, sockets, reviewed) {
  const sorted = { bus: [], cut: [], unreviewed: [], xServer: 0 };
  for (const wait of waits) {
    if (ONLY_THE_X_SERVER.test(wait.target)) sorted.xServer += wait.count;
    else if (sockets.some((socket) => wait.target.includes(socket))) sorted.bus.push(wait);
    else if (wait.target.endsWith("+more")) sorted.cut.push(wait);
    else if (THREAD_WAITS.has(wait.kind) && !isIdle(wait) && !reviewed[lineOf(wait)]) sorted.unreviewed.push(wait);
  }
  return sorted;
}

export function byPlace(waits) {
  const places = new Map();
  for (const wait of waits) {
    const line = lineOf(wait);
    const held = places.get(line) ?? { line, count: 0, example: wait };
    held.count += wait.count;
    places.set(line, held);
  }
  return [...places.values()].sort((a, b) => b.count - a.count);
}

export function verdict(order, { bus, cut, unreviewed }) {
  const at = (step) => order.findIndex((entry) => entry.step === step);
  const fail = (why) => ({ state: "fail", why });
  const unproven = (why) => ({ state: "unproven", why });
  if (bus.length) return fail(`the main thread waited on a silent bus in ${bus.length} place(s)`);
  if (at("asked") < 0) return at("page") < 0 ? fail("the page never showed while the services were silent") : unproven("no silent service was asked anything, so nothing was stalled");
  if (at("handled") < 0) return fail("the click was never handled while the services were silent");
  if (at("released") >= 0 && at("released") < at("handled")) return fail("the click was handled only after the services answered");
  if (at("sent") < at("asked")) return fail("the click was sent before the stall began");
  if (cut.length) return unproven(`${cut.length} wait(s) on many things at once don't say on all of them`);
  if (unreviewed.length) return unproven(`the main thread waited for another thread in ${byPlace(unreviewed).length} place(s) nobody has reviewed`);
  return { state: "pass" };
}

function servePage() {
  const events = [];
  const server = http.createServer((request, response) => {
    const url = new URL(request.url, "http://127.0.0.1");
    if (url.pathname === "/event") {
      events.push(Object.fromEntries(url.searchParams));
      response.writeHead(204).end();
    } else response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" }).end(SMOKE_PAGE);
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done({
    url: `http://127.0.0.1:${server.address().port}/smoke`,
    seen: (type) => events.filter((event) => event.type === type),
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  })));
}

async function until(what, test, { giveUpMs, exit }) {
  const deadline = Date.now() + giveUpMs;
  for (;;) {
    const found = await test();
    if (found) return found;
    if (exit()) throw new Error(`Ardia exited (${JSON.stringify(exit())}) while waiting for ${what}`);
    if (Date.now() > deadline) throw new Error(`gave up waiting for ${what}`);
    await tick();
  }
}

export function graphicsLibraries(modules) {
  return [...new Set(modules.map(({ path }) => path.split("/").pop()).filter((name) => /^(libEGL|libGL|libGLESv2|libvulkan|libgallium)/.test(name)))].sort();
}

export function readReviewed() {
  return JSON.parse(readFileSync(new URL("./reviewed-waits.json", import.meta.url), "utf8"));
}

export async function stallRun({ layout, services, out, giveUpMs, noSandbox, recorder, symbols = [] }) {
  mkdirSync(out, { recursive: true });
  const data = mkdtempSync(join(tmpdir(), "ardia-stall-"));
  const order = [];
  const undo = [() => rmSync(data, { recursive: true, force: true })];
  const silent = {};
  let log = "";
  let failure = null;
  let sorted = { bus: [], cut: [], unreviewed: [], xServer: 0 };
  const tables = [];
  let graphics = [];
  const readWaits = () => {
    if (!tables.length) tables.push(...recordings(recorded).map((path) => readTripwire(path)));
    if (!tables.length) throw new Error("the recorder wrote nothing, so nobody knows what the main thread waited on");
    graphics = graphicsLibraries(tables.flatMap((table) => table.modules()));
    const named = tables.flatMap((table) => namedWaits(table, table.waits({ to: table.mark() }), new Namer(symbols)));
    sorted = sortWaits(named, [silent.session, silent.system].map(({ address }) => socketOf(address)), readReviewed());
  };
  const recorded = join(out, "waits");
  mkdirSync(recorded, { recursive: true });
  try {
    const page = await servePage();
    undo.push(() => page.close());
    for (const bus of ["session", "system"]) {
      const daemon = await startPrivateBus();
      undo.push(() => daemon.stop());
      const names = services.flatMap((service) => (service.standIn.bus === bus ? service.standIn.names : []));
      silent[bus] = await SilentServices.start(daemon.address, names);
      silent[bus].address = daemon.address;
      undo.push(() => silent[bus].close());
    }
    seedSession(data);
    const marker = randomUUID();
    const folders = Object.fromEntries(["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"].map((name) => {
      const folder = mkdtempSync(join(tmpdir(), "ardia-xdg-"));
      undo.push(() => rmSync(folder, { recursive: true, force: true }));
      return [name, folder];
    }));
    const env = { ...process.env, ...folders, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: data, [RUN_MARKER]: marker, RUST_LOG: "info", DBUS_SESSION_BUS_ADDRESS: silent.session.address, DBUS_SYSTEM_BUS_ADDRESS: silent.system.address };
    const { command, args, env: launchEnv } = displayLaunch({ noSandbox }, layout.launcher, env);
    const app = spawn(command, args, { cwd: layout.runtime, env: recorderEnv(recorder, recorded, { program: "ardia" }, launchEnv), detached: true, stdio: ["ignore", "pipe", "pipe"] });
    let gone = null;
    app.on("error", (error) => (gone = { error: error.message }));
    app.on("exit", (code, signal) => (gone = { code, signal }));
    for (const stream of [app.stdout, app.stderr]) stream.on("data", (chunk) => (log += chunk));
    const family = watchProcessFamily(app.pid, { marker });
    undo.push(() => family.stop());
    const waiting = { giveUpMs, exit: () => gone };

    const socket = join(data, SOCKET_NAME);
    const control = await until("the control socket", () => existsSync(socket) && tryConnectUnix(socket).catch(() => null), waiting);
    undo.push(() => control.close());
    let id = 0;
    const ask = (method, params = {}) => control.request((id += 1), method, params, giveUpMs);
    await ask("hello", { protocol: CONTROL_PROTOCOL });
    await until("a started window", async () => statusReady(await ask("status")), waiting);
    order.push({ step: "window" });
    await ask("new_tab", { url: page.url });
    const viewport = await until("the page to load", () => latestViewport(page.seen("ready")), waiting);
    order.push({ step: "page" });
    const display = await until("the X display", () => xDisplayOf(markedEnvirons(marker), process.env), waiting);
    const frame = join(out, "frame.ppm");
    const shown = await until("the page on screen", () => {
      const found = findPage(captureX11Frame(display, frame), viewport);
      return found.ok ? found : null;
    }, waiting);

    const held = [...silent.session.holding(), ...silent.system.holding()];
    if (held.length) order.push({ step: "asked", questions: held.map(({ name, member }) => `${name} ${member}`) });
    order.push({ step: "sent" });
    clickX11(display, pagePressAway(shown.page), 1);
    await until("the page to report the click", () => page.seen("click").length > 0, waiting);
    order.push({ step: "handled" });
    readWaits();
    silent.session.release();
    silent.system.release();
    order.push({ step: "released" });
    const ended = gone ? null : once(app, "exit");
    await ask("quit");
    await Promise.race([ended, until("Ardia to quit", () => gone, waiting)]);
    order.push({ step: "quit", ...gone });
  } catch (error) {
    failure = error.message;
    if (!order.some(({ step }) => step === "handled")) {
      try {
        readWaits();
      } catch (unread) {
        failure += `; ${unread.message}`;
      }
    }
  } finally {
    for (const table of tables) table.close();
    for (const step of undo.reverse()) await Promise.resolve(step()).catch(() => {});
    rmSync(join(out, "frame.ppm"), { force: true });
  }
  const judged = verdict(order, sorted);
  if (failure) judged.state = "fail";
  const asked = [...new Set([silent.session, silent.system].flatMap((bus) => bus?.calls ?? []).map(({ name, member }) => `${name} ${member}`))];
  const result = { services: services.map((service) => service.id), state: judged.state, why: [failure, judged.why].filter(Boolean).join("; "), asked, askedServices: services.filter((service) => service.standIn.names.some((name) => asked.some((question) => question.startsWith(`${name} `)))).map(({ id }) => id), graphics, ...sorted, order };
  writeFileSync(join(out, "result.json"), `${JSON.stringify(result, null, 2)}\n`);
  writeFileSync(join(out, "app.log"), log);
  return result;
}

async function main() {
  const { values } = parseArgs({ options: { app: { type: "string" }, package: { type: "string" }, out: { type: "string" }, service: { type: "string", multiple: true }, each: { type: "boolean" }, symbols: { type: "string", multiple: true, default: [] }, "give-up": { type: "string", default: "120" }, "no-sandbox": { type: "boolean" }, help: { type: "boolean", short: "h" } } });
  if (values.help) return console.log(USAGE);
  if (Boolean(values.app) === Boolean(values.package) || !values.out) throw new Error(USAGE);
  const known = readTable().services.filter((service) => service.standIn);
  const chosen = values.service ? values.service.map((id) => known.find((service) => service.id === id) ?? fail(`no service ${id} with a stand-in`)) : known;
  const scratch = mkdtempSync(join(tmpdir(), "ardia-stall-app-"));
  try {
    const recorder = build(join(scratch, RECORDER));
    const layout = values.package ? unpackPackage(values.package, scratch) : resolveAppLayout(values.app);
    const run = async (services, label) => {
      const result = await stallRun({ layout, services, out: resolve(values.out, label), giveUpMs: Number(values["give-up"]) * 1000, noSandbox: values["no-sandbox"], recorder, symbols: values.symbols });
      console.log(`${SHOWN[result.state]}  ${label}${result.why ? `: ${result.why}` : ""}`);
      console.log(`      steps: ${result.order.map(({ step }) => step).join(" -> ")}`);
      console.log(`      graphics libraries: ${result.graphics.join(", ") || "none"}`);
      console.log(`      waits on the X server alone, which nothing stalled: ${result.xServer}`);
      for (const question of result.asked) console.log(`      asked ${question}`);
      for (const kind of ["bus", "cut", "unreviewed"]) {
        for (const { line, count, example } of byPlace(result[kind])) {
          console.log(`      ${kind}: ${count} x ${line}`);
          console.log(`        ${example.call} ${example.target}: ${example.stack.slice(0, 8).map(({ name, guessed }) => `${guessed ? "~" : ""}${name}`).join(" < ")}`);
        }
      }
      if (result.state !== "pass") process.exitCode = Math.max(process.exitCode ?? 0, result.state === "fail" ? 2 : 1);
      return result;
    };
    const first = await run(chosen, chosen.length === 1 ? chosen[0].id : "all");
    if (values.each && chosen.length > 1) {
      for (const service of chosen) {
        if (first.askedServices.includes(service.id)) await run([service], service.id);
        else console.log(`UNPROVEN  ${service.id}: launching and clicking a page doesn't ask it anything`);
      }
    }
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

function fail(why) {
  throw new Error(why);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message);
    process.exit(3);
  });
}
