#!/usr/bin/env node
// Records every blocking call a program's main thread enters, without changing the program.
//
//   scripts/ci/tripwire.mjs build --out LIBRARY
//   scripts/ci/tripwire.mjs selftest
//   scripts/ci/tripwire.mjs symbols --manifest FILE --target DIR --out DIR
//   scripts/ci/tripwire.mjs run --out DIR [--program NAME] [--all-threads] -- <command> [args…]
//   scripts/ci/tripwire.mjs report --out DIR [--symbols DIR]… [--program NAME] [--under TEXT] [--top N] [--json FILE]
//   scripts/ci/tripwire.mjs compare FILE FILE…
//   scripts/ci/tripwire.mjs count --at TEXT [--at TEXT]… FILE…
//   scripts/ci/tripwire.mjs check --baseline FILE [--write] FILE
//
// build compiles tools/tripwire for this OS. selftest proves it sees one call of each kind, with its stack and in order.
// symbols keeps the function names of the test binaries gpui-tests.py strips, by build ID, for report's --symbols.
// run preloads it into the command and every program it starts; --program keeps one executable's recordings.
// report --under keeps programs whose path contains TEXT. compare takes report's --json files of the same commit and
// names every line that wasn't in all of them; it fails when there is one.
// count adds up, for each of those files, the waits whose stack has a function containing every TEXT; guessed frames
// don't count.
// check takes one such file and fails on a wait the baseline doesn't list, and on a listed one that is gone, so the
// baseline only shrinks. --write replaces the baseline with this run's list.
// --all-threads is for libtest, which runs each test on a thread of its own.
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { countByService, serviceOf } from "../lib/tripwire-services.mjs";
import { checkBaseline, compareRuns, listOf, readBaseline, whyLeftOut } from "../lib/tripwire-list.mjs";
import { Namer, RECORDER, kindOf, namedWaits, openTripwire, readTripwire, recordings } from "../lib/tripwire.mjs";

const source = resolve(dirname(fileURLToPath(import.meta.url)), "../../tools/tripwire");

export class UsageError extends Error {}

const systems = {
  linux: { file: "linux.c", flags: ["-shared", "-Wno-nonnull-compare", "-static-libgcc"], libraries: ["-ldl"], preload: "LD_PRELOAD" },
  darwin: { file: "macos.c", flags: ["-dynamiclib"], libraries: [], preload: "DYLD_INSERT_LIBRARIES" },
};

function thisSystem(platform = process.platform) {
  const system = systems[platform];
  if (!system) throw new UsageError(`there is no recorder for ${platform} yet`);
  return system;
}

export function build(out) {
  const { file, flags, libraries } = thisSystem();
  mkdirSync(dirname(resolve(out)), { recursive: true });
  const shared = ["-std=gnu11", "-O2", "-g", "-fPIC", "-fvisibility=hidden", "-fno-omit-frame-pointer", "-Wall", "-Wextra", "-Werror"];
  const done = spawnSync("cc", [...shared, ...flags, "-o", resolve(out), file, "recorder.c", ...libraries], { cwd: source, stdio: ["ignore", "inherit", "inherit"] });
  if (done.status !== 0) throw new Error("compiling the recorder failed");
  return resolve(out);
}

export function recorderEnv(library, folder, { program, allThreads = false } = {}, base = process.env, platform = process.platform) {
  const { preload } = thisSystem(platform);
  const env = { ...base, [preload]: [library, base[preload]].filter(Boolean).join(":"), ARDIA_TRIPWIRE_DIR: resolve(folder) };
  if (program) env.ARDIA_TRIPWIRE_PROGRAM = program;
  if (allThreads) env.ARDIA_TRIPWIRE_THREADS = "all";
  return env;
}

export function selftestProblems(waits, [before, afterWorker, end], platform = process.platform) {
  const problems = [];
  const expect = (kind, call, site, target = "") => {
    const found = waits.find((wait) => wait.kind === kind && wait.call === call && wait.target.includes(target) && wait.stack.some(({ name }) => name === site));
    if (!found) problems.push(`missed ${kind} ${call} in ${site}`);
  };
  expect("file", "open", "wait_for_a_file", "probe");
  expect("file", "write", "wait_for_a_file", "probe");
  expect("flush", "fsync", "wait_for_a_file", "probe");
  expect("condition", "pthread_cond_wait", "wait_for_a_condition");
  expect("join", "pthread_join", "wait_for_a_condition");
  expect("socket", platform === "linux" ? "recv" : "recvfrom", "wait_for_a_socket", "socket:pair");
  expect("poll", "poll", "wait_for_a_socket", "socket:pair");
  if (platform === "linux") expect("condition", "futex", "wait_for_a_lock", "with a limit");
  expect("process", "fork", "wait_for_a_program");
  expect("process", "waitpid", "wait_for_a_program");
  if (platform === "darwin" && !waits.some((wait) => wait.kind === "message" && /^message:libxpc.dylib:\d+$/.test(wait.target) && wait.stack.some(({ name }) => name === "wait_for_a_message"))) problems.push("missed the message in wait_for_a_message, or the library that sent it");
  expect("semaphore", platform === "linux" ? "sem_wait" : "dispatch_semaphore_wait", "wait_for_a_semaphore");
  expect("file", "stat", "main", "/no/such/file");
  expect("file", "stat", "look_inside_a_callback", "/no/such/callback");
  if (platform === "darwin" && !waits.some((wait) => wait.target === "/no/such/callback" && wait.stack[1]?.name.includes("sort"))) problems.push("a system library's frame has no name");
  if (platform === "darwin" && waits.some((wait) => wait.stack.some(({ module, name }) => module === "dyld" && !name.startsWith("dyld+")))) problems.push("a frame of the system loader has a guessed name");
  if (before < 3) problems.push(`three calls came before the first point, but it reads ${before}`);
  if (afterWorker !== before) problems.push("a worker's file read was recorded as the main thread's");
  if (end <= afterWorker) problems.push("the points don't move");
  if (waits.some((wait) => wait.call.startsWith("send"))) problems.push("a send that can't block was recorded");
  const polls = waits.filter((wait) => wait.kind === "poll").reduce((sum, wait) => sum + wait.count, 0);
  if (polls !== 2) problems.push(`two polls can block, but ${polls} were recorded`);
  if (platform === "linux" && !waits.some((wait) => wait.kind === "poll" && /^socket:pair .* \+more$/.test(wait.target))) problems.push("a socket at the end of a long poll was cut off, or the cut isn't marked");
  return problems;
}

async function stuckProblems(library, program, folder) {
  const child = spawn(program, ["--stuck"], { env: recorderEnv(library, folder), stdio: ["ignore", "pipe", "inherit"] });
  try {
    await Promise.race([once(child.stdout, "data"), once(child, "exit")]);
    const table = openTripwire(folder, child.pid);
    try {
      while (child.exitCode === null && table.mark() === 0) await new Promise((next) => setTimeout(next, 10));
      const waits = namedWaits(table, table.waits({ on: "socket:pair" }));
      const running = child.exitCode === null && child.signalCode === null;
      const found = waits.length === 1 && waits[0].stack[0].name.includes("wait_for_an_answer_that_never_comes");
      return running && found ? [] : ["a program that is still stuck can't be read"];
    } finally {
      table.close();
    }
  } finally {
    child.kill("SIGKILL");
  }
}

async function selftest() {
  const work = mkdtempSync(join(tmpdir(), "ardia-tripwire-"));
  try {
    const library = build(join(work, RECORDER));
    const program = join(work, "selftest");
    const compiled = spawnSync("cc", ["-O1", "-g", "-o", program, "selftest.c", ...thisSystem().libraries], { cwd: source, stdio: ["ignore", "inherit", "inherit"] });
    if (compiled.status !== 0) throw new Error("compiling the selftest failed");
    const folder = join(work, "out");
    mkdirSync(folder);
    const done = spawnSync(program, [join(work, "probe")], { env: recorderEnv(library, folder), encoding: "utf8" });
    if (done.status !== 0) throw new Error(`the selftest ended ${done.status ?? done.signal}: ${done.stderr}`);
    const [path] = recordings(folder);
    if (!path) throw new Error("the selftest recorded nothing");
    const table = readTripwire(path);
    const waits = namedWaits(table, table.waits());
    const problems = selftestProblems(waits, done.stdout.trim().split(" ").map(Number));
    const used = new Set(waits.flatMap((wait) => wait.frames.map(({ module }) => module)));
    if (table.modules().some((_, index) => !used.has(index))) problems.push("a library no stack uses takes up room in the recording");
    problems.push(...(await stuckProblems(library, program, folder)));
    for (const wait of waits) console.log(`${wait.kind} ${wait.call} ${wait.target} x${wait.count}: ${wait.stack.slice(0, 4).map(({ name }) => name).join(" < ")}`);
    if (problems.length) throw new Error(problems.join("\n"));
    console.log(`PASS  ${waits.length} kinds of wait seen, in order, with their stacks, and a stuck program read while it was stuck`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

export function testBinaries(manifest) {
  return [...new Set([...manifest.executables.map((row) => row[2]), ...manifest.standard.map((row) => row[3])])].sort();
}

function tool(command, args) {
  const done = spawnSync(command, args, { encoding: "utf8" });
  if (done.status !== 0) throw new Error(`${command} failed: ${done.error?.message ?? done.stderr}`);
  return done.stdout;
}

function keepSymbols({ manifest, target, out }) {
  const binaries = testBinaries(JSON.parse(readFileSync(manifest, "utf8")));
  for (const binary of binaries) {
    const path = join(target, binary);
    const id = /Build ID: ([0-9a-f]+)/.exec(tool("readelf", ["-n", path]))?.[1];
    if (!id) throw new Error(`${path} has no build ID, so its stacks could never be named`);
    const folder = join(out, ".build-id", id.slice(0, 2));
    mkdirSync(folder, { recursive: true });
    tool("objcopy", ["--only-keep-debug", path, join(folder, `${id.slice(2)}.debug`)]);
  }
  console.log(`kept the names of ${binaries.length} test binaries in ${out}`);
}

function runCommand({ out, program, allThreads, command }) {
  mkdirSync(out, { recursive: true });
  const library = build(join(out, RECORDER));
  const done = spawnSync(command[0], command.slice(1), { stdio: "inherit", env: recorderEnv(library, out, { program, allThreads }) });
  if (done.error) throw done.error;
  return done.status ?? 1;
}

export function group(waits) {
  const groups = new Map();
  for (const wait of waits) {
    const stack = wait.stack.map(({ name, guessed }) => (guessed ? `~${name}` : name));
    const key = JSON.stringify([wait.kind, wait.call, stack]);
    const held = groups.get(key) ?? { service: serviceOf(wait), kind: wait.kind, call: wait.call, count: 0, targets: [], stack };
    held.count += wait.count;
    if (held.targets.length < 5 && !held.targets.includes(wait.target)) held.targets.push(wait.target);
    groups.set(key, held);
  }
  return [...groups.values()].sort((a, b) => b.count - a.count);
}

function report({ out, symbols, program, under, top, json }) {
  const namer = new Namer(symbols);
  const all = [];
  for (const path of recordings(out)) {
    const table = readTripwire(path);
    try {
      if (program && table.program.split("/").pop() !== program) continue;
      if (under && !table.program.includes(under)) continue;
      if (table.dropped()) throw new Error(`${path} was full and lost ${table.dropped()} waits`);
      const waits = namedWaits(table, table.entries(), namer);
      console.log(`${path}: ${table.mark()} waits, ${waits.length} different`);
      all.push(...waits);
    } finally {
      table.close();
    }
  }
  const groups = group(all);
  console.log(`by service: ${JSON.stringify(countByService(all))}`);
  if (json) writeFileSync(json, `${groups.map((one) => JSON.stringify(one)).join("\n")}\n`);
  for (const one of groups.slice(0, top)) console.log(`${one.count}\t${one.service}\t${one.kind}\t${one.call}\t${one.targets[0] ?? ""}\t${one.stack.slice(0, 8).join(" < ")}`);
}

function compare({ files }) {
  const runs = files.map(readReport);
  const lists = runs.map(listOf);
  const reasons = new Set(runs.flat().map(whyLeftOut).filter(Boolean));
  for (const reason of [...reasons].sort()) console.log(`left out: ${reason}`);
  const { always, sometimes } = compareRuns(lists);
  console.log(`${always.length} lines in all ${files.length} runs, ${sometimes.length} in only some`);
  for (const { line, counts } of sometimes) console.log(`${counts.join(" ")}\t${line}`);
  return sometimes.length ? 1 : 0;
}

const readReport = (file) => readFileSync(file, "utf8").split("\n").filter(Boolean).map(fromReport);

export function countAt(waits, texts) {
  const under = ({ stack }) => texts.every((text) => stack.some(({ name, guessed }) => !guessed && name.includes(text)));
  return waits.filter(under).reduce((sum, { count }) => sum + count, 0);
}

function check({ files: [file], baseline, write }) {
  const waits = readReport(file);
  const list = listOf(waits);
  if (list.size === 0) throw new Error(`${file} lists no waits at all, so nothing was recorded`);
  if (write) {
    writeFileSync(baseline, `${[...list.keys()].sort().join("\n")}\n`);
    console.log(`wrote ${list.size} lines to ${baseline}`);
    return 0;
  }
  const { added, gone } = checkBaseline(readBaseline(readFileSync(baseline, "utf8")), list);
  for (const line of added) {
    const example = waits.find((wait) => listOf([wait]).has(line));
    console.log(`NEW   the main thread now waits here: ${line}\n      ${example.call} ${example.target}\n      ${example.stack.slice(0, 12).map(({ name }) => name).join("\n      < ")}`);
  }
  for (const line of gone) console.log(`GONE  take this line out of ${baseline}: ${line}`);
  console.log(`${list.size} kinds of wait, ${added.length} new, ${gone.length} gone`);
  return added.length || gone.length ? 1 : 0;
}

export function fromReport(row) {
  const { targets, stack, ...rest } = JSON.parse(row);
  const wait = { ...rest, target: targets[0] ?? "", stack: stack.map((name) => ({ name: name.replace(/^~/, ""), guessed: name.startsWith("~") })) };
  return { ...wait, kind: kindOf(wait) };
}

export function parseArgs(argv) {
  const [action, ...rest] = argv;
  const options = { action, at: [], files: [], symbols: [], top: 40, allThreads: false, command: [] };
  const valued = { "--baseline": "baseline", "--manifest": "manifest", "--target": "target", "--out": "out", "--program": "program", "--json": "json", "--under": "under", "--top": "top" };
  for (let index = 0; index < rest.length; index += 1) {
    const arg = rest[index];
    if (arg === "--") {
      options.command = rest.slice(index + 1);
      break;
    }
    if (arg === "--all-threads") options.allThreads = true;
    else if (arg === "--write") options.write = true;
    else if (arg === "--symbols" || arg === "--at" || valued[arg]) {
      const value = rest[(index += 1)];
      if (value === undefined) throw new UsageError(`${arg} needs a value`);
      if (arg === "--symbols") options.symbols.push(value);
      else if (arg === "--at") options.at.push(value);
      else options[valued[arg]] = arg === "--top" ? Number(value) : value;
    } else if (["compare", "check", "count"].includes(action) && !arg.startsWith("-")) options.files.push(arg);
    else throw new UsageError(`unknown option ${arg}`);
  }
  if (!["build", "selftest", "symbols", "run", "report", "compare", "check", "count"].includes(action)) throw new UsageError("choose build, selftest, symbols, run, report, compare, check or count");
  if (action === "compare" && options.files.length < 2) throw new UsageError("compare needs two files or more");
  if (action === "count" && !(options.at.length && options.files.length)) throw new UsageError("count needs --at and a file");
  if (action === "check" && !(options.baseline && options.files.length === 1)) throw new UsageError("check needs --baseline and one file");
  if (!["selftest", "compare", "check", "count"].includes(action) && !options.out) throw new UsageError(`${action} needs --out`);
  if (action === "symbols" && !(options.manifest && options.target)) throw new UsageError("symbols needs --manifest and --target");
  if (action === "run" && options.command.length === 0) throw new UsageError("run needs -- and a command");
  return options;
}

async function main(argv) {
  if (argv.includes("--help") || argv.includes("-h")) {
    const lines = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
    console.log(lines.slice(0, lines.findIndex((line) => !line.startsWith("//"))).map((line) => line.replace(/^\/\/ ?/, "")).join("\n"));
    return 0;
  }
  const options = parseArgs(argv);
  if (options.action === "build") build(options.out);
  else if (options.action === "selftest") await selftest();
  else if (options.action === "symbols") keepSymbols(options);
  else if (options.action === "compare") return compare(options);
  else if (options.action === "check") return check(options);
  else if (options.action === "count") {
    for (const file of options.files) console.log(`${countAt(readReport(file), options.at)}\t${file}`);
  }
  else if (options.action === "run") return runCommand(options);
  else report(options);
  return 0;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    process.exitCode = await main(process.argv.slice(2));
  } catch (error) {
    console.error(`tripwire: ${error.message}`);
    process.exitCode = error instanceof UsageError ? 64 : 1;
  }
}
