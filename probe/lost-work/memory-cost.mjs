#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { totalmem, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { NoResult, colourArea, keptOnMaximum, launch, pause, sleepReasons } from "./memory-saver.mjs";
import { startColour, startPages } from "./pages.mjs";

const USAGE = `usage: node memory-cost.mjs --without DIR --with DIR --out DIR [--repo DIR] [--rounds N] [--limit-minutes N]

Opens the same tabs in the same order in two builds of a packaged Linux Ardia, with Memory Saver on Maximum, waits until no
more tabs go to sleep, and compares how many stay awake and how much memory (PSS) all of Ardia's processes use.
Each round runs both builds side by side and swaps which one starts first. Exits 0 when every round gave numbers, else 3.`;

const MIB = 1024;

export const MIX = ["socket", "plain", "closedSocket", "socket", "untouched", "form", "socket", "plain", "closedSocket", "socket", "untouched", "socket", "plain", "closedSocket", "socket", "untouched"];

export function pagesFor(keep) {
  const seen = {};
  const named = MIX.map((kind) => ({ kind, name: `${kind}-${(seen[kind] = (seen[kind] ?? 0) + 1)}` }));
  return [...named, ...Array.from({ length: keep }, (_, at) => ({ kind: "plain", name: `newest-${at + 1}` }))];
}

export function parseProcesses(text, runtime) {
  const rows = [];
  for (const part of text.split("== ").slice(1)) {
    const [head, exe = "", command = "", ...rest] = part.split("\n");
    if (!exe.startsWith(runtime)) continue;
    const pss = /^Pss:\s+(\d+) kB/m.exec(rest.join("\n"));
    const swap = /^SwapPss:\s+(\d+) kB/m.exec(rest.join("\n"));
    rows.push({ pid: Number(head), type: /--type=([\w-]+)/.exec(command)?.[1] ?? (exe.endsWith("handler") ? "crash handler" : "browser"), extension: command.includes("--extension-process"), pss: pss ? Number(pss[1]) : null, swap: swap ? Number(swap[1]) : 0 });
  }
  return rows;
}

const SCRIPT = `for p in "$@"; do echo "== $p"; readlink "/proc/$p/exe" || echo; tr '\\0\\n' '  ' < "/proc/$p/cmdline"; echo; cat "/proc/$p/smaps_rollup"; done 2>/dev/null; true`;

export function measure(app) {
  const got = spawnSync("sudo", ["-n", "sh", "-c", SCRIPT, "sh", ...app.pids().map(String)], { encoding: "utf8", maxBuffer: 1 << 26 });
  if (got.status !== 0) throw new NoResult(`reading process memory failed: ${got.stderr}`);
  return parseProcesses(got.stdout, app.runtime);
}

export function totals(rows) {
  const unread = rows.filter(({ pss }) => pss === null).length;
  if (unread || !rows.length) throw new NoResult(`${unread} of ${rows.length} processes had no readable memory`);
  const sum = (list) => list.reduce((all, { pss, swap }) => all + pss + swap, 0) / MIB;
  const pages = rows.filter(({ type, extension }) => type === "renderer" && !extension);
  return { total: sum(rows), renderers: sum(pages), rendererCount: pages.length, processes: rows.length };
}

export async function side(app, pages, server, { ready = async () => {}, settleMs = 200_000, limitMs, floorMs = 600_000, pollMs = 10_000, patienceMs = 45_000, read = measure }) {
  const tabs = new Map();
  const until = async (test, what) => {
    const limit = Date.now() + patienceMs;
    for (;;) {
      const found = await test();
      if (found) return found;
      app.check();
      if (Date.now() > limit) throw new NoResult(what);
      await pause(Math.min(150, pollMs));
    }
  };
  for (const { name, kind } of pages) {
    tabs.set(name, await app.open(server.url(name)));
    await until(() => server.reports(name, "loaded")[0], `${name} never loaded`);
    if (kind === "untouched") continue;
    const at = await until(async () => colourArea(await app.capture(), startColour(server.page(name).index)), `${name} never reached the screen`);
    await app.click(at);
    await until(() => (kind === "form" ? server.reports(name, "loaded").find(({ state }) => state === "receipt") : server.reports(name, "done")[0]), `a click on ${name} did nothing`);
  }
  await ready();
  const opened = Date.now();
  const awakeTabs = async () => {
    const rows = new Map((await app.tabs()).map((tab) => [tab.id, tab.page]));
    return pages.filter(({ name }) => rows.get(tabs.get(name)) !== "asleep").map(({ name }) => name);
  };
  const before = totals(read(app));
  let awake = await awakeTabs();
  let changed = Date.now();
  let settled = false;
  while (Date.now() - opened < limitMs) {
    app.check();
    const now = await awakeTabs();
    if (now.join() !== awake.join()) changed = Date.now();
    awake = now;
    if (Date.now() - opened >= floorMs + settleMs && Date.now() - changed >= settleMs) {
      settled = true;
      break;
    }
    await pause(pollMs);
  }
  const seen = [];
  for (let at = 0; at < 3; at += 1) {
    seen.push(totals(read(app)));
    await pause(Math.min(5_000, pollMs));
  }
  const after = seen.sort((a, b) => a.total - b.total)[1];
  const reasons = sleepReasons(app.log());
  return { settled, before, after, awake: awake.map((name) => ({ name, why: reasons.get(tabs.get(name))?.at(-1) ?? "no line about this tab" })), opened: pages.length };
}

const mib = (value) => `${value.toFixed(0)} MiB`;
const range = (values) => {
  const sorted = [...values].sort((a, b) => a - b);
  return `${mib(sorted[Math.floor(sorted.length / 2)])} (${sorted.map((value) => value.toFixed(0)).join(", ")})`;
};

export function summary(rounds, newest) {
  const lines = [];
  for (const label of ["without", "with"]) {
    const list = rounds.map((round) => round[label]);
    lines.push(`${label.toUpperCase().padEnd(8)} tabs awake ${list.map(({ awake }) => awake.length).join(", ")} of ${list[0].opened}; memory with every tab awake ${range(list.map(({ before }) => before.total))}; after the sleeps ${range(list.map(({ after }) => after.total))}`);
  }
  const more = rounds.map((round) => round.with.after.total - round.without.after.total);
  const extra = rounds.map((round) => round.with.awake.length - round.without.awake.length);
  lines.push(`COST     memory with the fix minus without, per round: ${range(more)}; extra tabs awake per round: ${extra.join(", ")}`);
  if (extra.every((count) => count > 0)) lines.push(`PER TAB  ${range(more.map((value, at) => value / extra[at]))} for each extra tab kept awake`);
  else lines.push("PER TAB  no number: the two builds kept the same tabs awake in at least one round");
  const kept = rounds.map(({ with: { awake, after } }) => ({ count: awake.length, each: after.renderers / Math.max(1, after.rendererCount) }));
  lines.push(`PAGES    with the fix, the average page process uses ${range(kept.map(({ each }) => each))}`);
  lines.push(`NOTE     the ${newest} newest tabs always stay awake; the pages here are almost empty, so a real page costs more, and the mix of tabs is a guess`);
  return lines;
}

function parse(argv) {
  const options = { rounds: 3, limitMinutes: 30, repo: process.cwd() };
  for (let at = 0; at < argv.length; at += 2) {
    const key = { "--without": "without", "--with": "with", "--out": "out", "--repo": "repo", "--rounds": "rounds", "--limit-minutes": "limitMinutes" }[argv[at]];
    if (!key || argv[at + 1] === undefined) throw new Error(`bad option ${argv[at]}`);
    options[key] = ["rounds", "limitMinutes"].includes(key) ? Number(argv[at + 1]) : resolve(argv[at + 1]);
  }
  if (!options.without || !options.with || !options.out) throw new Error("--without, --with and --out are required");
  return options;
}

async function main() {
  let options;
  try {
    options = parse(process.argv.slice(2));
  } catch (error) {
    console.error(`${error.message}\n\n${USAGE}`);
    process.exit(64);
  }
  mkdirSync(options.out, { recursive: true });
  const report = join(options.out, "memory.txt");
  writeFileSync(report, "");
  const print = (line) => {
    console.log(line);
    appendFileSync(report, `${line}\n`);
  };
  const smoke = await import(pathToFileURL(join(options.repo, "scripts/linux/smoke-gpui.mjs")).href);
  const keep = keptOnMaximum(totalmem());
  const available = () => Number(/MemAvailable:\s+(\d+)/.exec(readFileSync("/proc/meminfo", "utf8"))[1]) / MIB;
  print(`SET UP   ${pagesFor(keep).length} tabs, same order in both builds: ${pagesFor(keep).map(({ name }) => name).join(", ")}`);
  const rounds = [];
  let code = 0;
  for (let round = 1; round <= options.rounds; round += 1) {
    const work = mkdtempSync(join(tmpdir(), "ardia-memory-cost-"));
    const order = round % 2 ? ["without", "with"] : ["with", "without"];
    const apps = {};
    const servers = [];
    let lowest = available();
    const watch = setInterval(() => (lowest = Math.min(lowest, available())), 5_000);
    let arrived = 0;
    let free;
    const both = new Promise((done) => (free = done));
    const ready = async () => {
      arrived += 1;
      if (arrived === order.length) free();
      await both;
    };
    try {
      for (const label of order) {
        cpSync(options[label], join(work, label), { recursive: true, verbatimSymlinks: true });
        apps[label] = await launch({ app: join(work, label), out: join(options.out, `round-${round}-${label}`), noSandbox: false, env: {} }, smoke);
      }
      const results = await Promise.all(order.map(async (label) => {
        const pages = pagesFor(keep);
        const server = await startPages(pages);
        servers.push(server);
        return [label, await side(apps[label], pages, server, { ready, limitMs: options.limitMinutes * 60_000 })];
      }));
      const result = Object.fromEntries(results);
      for (const label of ["without", "with"]) {
        const { settled, awake, before, after } = result[label];
        print(`ROUND ${round}  ${label.padEnd(7)} ${awake.length} tabs awake, ${after.rendererCount} page processes; ${mib(before.total)} before, ${mib(after.total)} after${settled ? "" : "; NOT SETTLED"}`);
        for (const { name, why } of awake) print(`           awake: ${name.padEnd(16)} ${why}`);
        if (!settled) throw new NoResult(`the ${label} build was still putting tabs to sleep`);
      }
      print(`ROUND ${round}  lowest free memory on the machine ${mib(lowest)}`);
      if (lowest < 3072) throw new NoResult("the machine ran short of memory, which changes what Memory Saver does");
      rounds.push(result);
    } catch (error) {
      code = 3;
      print(`ROUND ${round}  NO RESULT  ${error instanceof NoResult ? error.message : error.stack}`);
      free();
    } finally {
      clearInterval(watch);
      await Promise.all(Object.values(apps).map((app) => app.stop().catch((error) => print(`ROUND ${round}  stopping failed: ${error.message}`))));
      await Promise.all(servers.map((server) => server.close()));
      rmSync(work, { recursive: true, force: true });
    }
  }
  writeFileSync(join(options.out, "memory.json"), JSON.stringify(rounds, null, 1));
  if (rounds.length) for (const line of summary(rounds, keep)) print(line);
  print(`DONE     ${rounds.length} of ${options.rounds} rounds gave numbers`);
  process.exit(rounds.length === options.rounds ? code : 3);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main();
