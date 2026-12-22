import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { KINDS, Namer, RECORDER, kindOf, namedWaits, nearestSymbols, openTripwire, plainName, readTripwire } from "../lib/tripwire.mjs";
import { checkBaseline, compareRuns, isIdle, listOf, readBaseline, siteOf, whyLeftOut } from "../lib/tripwire-list.mjs";
import { countByService, serviceOf } from "../lib/tripwire-services.mjs";
import { UsageError, countAt, group, parseArgs, recorderEnv, selftestProblems, testBinaries } from "./tripwire.mjs";

const HEADER = 312;
const MODULE = 280;
const ENTRY = 1464;

function recording({ modules = [], entries = [], steps = [], noted = steps.length, dropped = 0, journal = 16, allThreads = 0, pid = 7 } = {}) {
  const entriesAt = HEADER + MODULE * 4;
  const journalAt = entriesAt + ENTRY * 8;
  const file = Buffer.alloc(journalAt + journal * 8);
  file.writeBigUInt64LE(0x3230455249575254n, 0);
  [HEADER, MODULE, ENTRY, 4, 8, 160, journal, 0, modules.length, entries.length].forEach((value, index) => file.writeUInt32LE(value, 8 + index * 4));
  [dropped, noted, pid, allThreads].forEach((value, index) => file.writeBigUInt64LE(BigInt(value), 48 + index * 8));
  file.write("/opt/ardia/ardia", 80);
  modules.forEach(({ path, id }, index) => {
    const at = HEADER + index * MODULE;
    file.writeUInt32LE(id.length / 2, at + 24);
    file.write(id, at + 28, "hex");
    file.write(path, at + 48);
  });
  entries.forEach(({ kind, call, target = "", count = 1, frames = [], unwound = frames.length }, index) => {
    const at = entriesAt + index * ENTRY;
    file.writeBigUInt64LE(BigInt(index + 1), at);
    file.writeBigUInt64LE(BigInt(count), at + 8);
    [KINDS.indexOf(kind), frames.length, unwound].forEach((value, field) => file.writeUInt32LE(value, at + 16 + field * 4));
    file.write(call, at + 32);
    file.write(target, at + 64);
    frames.forEach(([module, offset], frame) => file.writeBigUInt64LE((BigInt(module) << 48n) | BigInt(offset), at + 184 + frame * 8));
  });
  steps.forEach(([slot, thread], number) => {
    file.writeUInt32LE(slot, journalAt + (number % journal) * 8);
    file.writeUInt32LE(thread, journalAt + (number % journal) * 8 + 4);
  });
  return file;
}

function inFolder(work) {
  const folder = mkdtempSync(join(tmpdir(), "tripwire-test-"));
  try {
    return work(folder);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

function saved(folder, contents) {
  const path = join(folder, "7-ardia.tripwire");
  writeFileSync(path, recording(contents));
  return path;
}

const entries = [
  { kind: "file", call: "open", target: "/data/session.json" },
  { kind: "poll", call: "poll", target: "socket:/run/bus" },
];

test("the waits between two points are the ones entered there, by the main thread only", () => {
  inFolder((folder) => {
    saved(folder, { entries, steps: [[0, 7], [1, 7], [1, 9], [1, 7], [0, 7]] });
    const table = openTripwire(folder, 7);
    assert.equal(table.mark(), 5);
    assert.deepEqual(table.waits({ from: 1, to: 4 }).map(({ call, count }) => [call, count]), [["poll", 2]]);
    assert.deepEqual(table.waits({ from: 1, to: 4, on: "session" }), []);
    assert.deepEqual(table.waits({ on: "/run/bus" }).map(({ target }) => target), ["socket:/run/bus"]);
    assert.deepEqual(table.waits({ kind: "file" }).map(({ count }) => count), [2]);
    table.close();
  });
});

test("a stretch the recording no longer holds is an error, never a shorter answer", () => {
  inFolder((folder) => {
    const table = readTripwire(saved(folder, { entries, journal: 4, steps: Array.from({ length: 6 }, () => [0, 7]) }));
    assert.throws(() => table.waits({ from: 0 }), /only holds the last 4 waits/);
    assert.equal(table.waits({ from: 2 })[0].count, 4);
    assert.throws(() => table.waits({ from: 5, to: 9 }), /no such points/);
    table.close();
  });
});

test("a full, foreign or cut recording is refused", () => {
  inFolder((folder) => {
    const full = readTripwire(saved(folder, { entries, steps: [[0, 7]], dropped: 2 }));
    assert.throws(() => full.waits(), /lost 2 waits/);
    full.close();
    const path = join(folder, "8-other.tripwire");
    writeFileSync(path, Buffer.alloc(4096));
    assert.throws(() => readTripwire(path), /not a tripwire recording/);
    writeFileSync(path, recording({ entries }).subarray(0, 2000));
    assert.throws(() => readTripwire(path), /cut short/);
    assert.throws(() => openTripwire(folder, 99), /process 99 recorded nothing/);
  });
});

test("symbols are the nearest one at or below, and hashes don't change a name", () => {
  const listing = ["0000000000001000 T first", "0000000000001100 t second", "0000000000001200 D data", "0000000000001300 W third"].join("\n");
  const names = nearestSymbols(listing, [0xfff, 0x1000, 0x10ff, 0x1250, 0x9999]);
  assert.deepEqual([...names], [[0xfff, ""], [0x1000, "first"], [0x10ff, "first"], [0x1250, "second"], [0x9999, "third"]]);
  assert.equal(plainName("ardia_app::boot::run::h0123456789abcdef"), "ardia_app::boot::run");
  assert.equal(plainName("ardia_app[0123456789abcdef]::boot::run"), "ardia_app::boot::run");
});

test("the recorder's own frames are left out, and frames it guessed are marked", () => {
  inFolder((folder) => {
    const modules = [{ path: `/tmp/${RECORDER}`, id: "aa11" }, { path: "/none/ardia", id: "bb22" }];
    const table = readTripwire(saved(folder, { modules, entries: [{ kind: "file", call: "open", frames: [[0, 16], [0, 32], [1, 64], [0xffff, 5]], unwound: 3 }], steps: [[0, 7]] }));
    const [wait] = namedWaits(table, table.waits(), new Namer());
    assert.deepEqual(wait.stack, [{ name: "ardia+0x40", module: "ardia", guessed: false }, { name: "?", module: "?", guessed: true }]);
    assert.deepEqual(group([wait, wait]).map(({ count, stack }) => [count, stack]), [[2, ["ardia+0x40", "~?"]]]);
    table.close();
  });
});

test("kinds and layout match the recorder's header", () => {
  const header = readFileSync(new URL("../../tools/tripwire/recorder.h", import.meta.url), "utf8");
  const listed = [...header.matchAll(/^ {2}TRIPWIRE_([A-Z]+)(?: = 1)?,$/gm)].map(([, name]) => name.toLowerCase());
  assert.deepEqual(KINDS.slice(1), listed);
  assert.match(header, /TRIPWIRE_MAGIC 0x3230455249575254ull/);
  const helper = readFileSync(new URL("../../crates/ardia-app/tests/common/tripwire.rs", import.meta.url), "utf8");
  const mirrored = [...helper.slice(0, helper.indexOf("];")).matchAll(/^ {4}"([a-z]+)",$/gm)].map(([, name]) => name);
  assert.deepEqual(mirrored, KINDS);
  assert.match(helper, /0x3230_4552_4957_5254/);
});

test("the recorder goes before anything already preloaded", () => {
  const env = recorderEnv("/r.so", "/out", { program: "ardia", allThreads: true }, { LD_PRELOAD: "/other.so" }, "linux");
  assert.equal(env.LD_PRELOAD, "/r.so:/other.so");
  assert.equal(env.ARDIA_TRIPWIRE_PROGRAM, "ardia");
  assert.equal(env.ARDIA_TRIPWIRE_THREADS, "all");
  assert.equal(recorderEnv("/r.so", "/out", {}, {}, "linux").LD_PRELOAD, "/r.so");
  assert.equal(recorderEnv("/r.dylib", "/out", {}, {}, "darwin").DYLD_INSERT_LIBRARIES, "/r.dylib");
  assert.throws(() => recorderEnv("/r", "/out", {}, {}, "win32"), /no recorder for win32/);
});

test("the selftest fails when nothing was seen", () => {
  assert.ok(selftestProblems([], [0, 0, 0]).length > 10);
});

test("options are checked", () => {
  assert.deepEqual(parseArgs(["run", "--out", "o", "--", "a", "--b"]).command, ["a", "--b"]);
  assert.throws(() => parseArgs(["run", "--out", "o"]), UsageError);
  assert.throws(() => parseArgs(["report"]), UsageError);
  assert.throws(() => parseArgs(["report", "--nope"]), UsageError);
  assert.throws(() => parseArgs([]), UsageError);
});

test("each wait counts for exactly one service", () => {
  const frame = (module, name = "") => ({ module, name });
  const cases = [
    [{ kind: "file", target: "/home/a/dbus/file" }, "disk"],
    [{ kind: "file", target: "/proc/self/maps" }, "kernel"],
    [{ kind: "poll", target: "socket:/run/user/1000/bus" }, "desktop bus"],
    [{ kind: "poll", target: "socket:@/tmp/.X11-unix/X99" }, "display server"],
    [{ kind: "message", target: "message:29212", stack: [frame("libsystem_kernel.dylib"), frame("SkyLight")] }, "window server"],
    [{ kind: "message", target: "message:1", stack: [frame("CoreFoundation", "_CFPasteboardCopyData"), frame("SkyLight")] }, "clipboard"],
    [{ kind: "message", target: "message:CoreFoundation:receive", stack: [frame("CoreFoundation")] }, "other"],
    [{ kind: "message", target: "message:libxpc.dylib:1", stack: [frame("libsystem_kernel.dylib"), frame("libxpc.dylib"), frame("LaunchServices")] }, "installed apps"],
    [{ kind: "message", target: "message:HIToolbox:1", stack: [frame("libsystem_kernel.dylib"), frame("HIToolbox"), frame("SkyLight")] }, "other"],
    [{ kind: "join" }, "own thread"],
  ];
  for (const [wait, service] of cases) assert.equal(serviceOf(wait), service, JSON.stringify(wait));
  assert.deepEqual(countByService([{ kind: "join", count: 2 }, { kind: "lock", count: 1 }, { kind: "file", count: 4 }]), { disk: 4, "own thread": 3 });
});

test("every binary of the test archive keeps its names, once", () => {
  const manifest = { executables: [["a", "b", "debug/deps/two", "f"]], standard: [["a", "b", ["lib"], "debug/deps/one", "f"], ["a", "c", ["lib"], "debug/deps/two", "f"]] };
  assert.deepEqual(testBinaries(manifest), ["debug/deps/one", "debug/deps/two"]);
  assert.throws(() => parseArgs(["symbols", "--out", "o"]), /--manifest and --target/);
});

const frames = (...names) => names.map((name) => ({ name: name.replace(/^~/, ""), guessed: name.startsWith("~") }));

test("a wait belongs to the nearest function of ours, not to the plumbing under it", () => {
  assert.equal(siteOf(frames("std::fs::read", "ardia_fs::read_text", "ardia_app::boot::run")), "ardia_fs::read_text");
  assert.equal(siteOf(frames("<std::fs::File as std::io::Read>::read", "gpui::app::App::update", "ardia_ui::window::open::{{closure}}")), "gpui::app::App::update < ardia_ui::window::open");
  assert.equal(siteOf(frames("std::sys::futex::wait", "gpui::text::shape")), "gpui::text::shape");
  assert.equal(siteOf(frames("libX11.so.6+0x1234", "~ardia_app::boot::run")), "libX11.so.6");
});

test("runs are compared by which lines they have, not by how often", () => {
  const wait = (name, count) => ({ kind: "file", target: "/a", count, stack: frames(name) });
  const { always, sometimes } = compareRuns([listOf([wait("ardia_app::a", 3), wait("ardia_app::b", 1)]), listOf([wait("ardia_app::a", 9)])]);
  assert.deepEqual(always.map(({ line, counts }) => [line, counts]), [["disk\tfile\tardia_app::a", [3, 9]]]);
  assert.deepEqual(sometimes.map(({ counts }) => counts), [[1, 0]]);
});

test("the event loop waiting for work is idle, and the same wait inside a handler is not", () => {
  const run = ["g_io_channel_new_file", "g_main_context_iteration", "base::MessagePumpGlib::Run(base::MessagePump::Delegate*)"];
  assert.ok(isIdle({ kind: "poll", stack: frames(...run, "~main") }));
  assert.ok(!isIdle({ kind: "poll", stack: frames("xcb_wait_for_reply64", "ardia_ui::draw", ...run, "main") }));
  assert.ok(!isIdle({ kind: "file", stack: frames(...run) }));
  assert.equal(listOf([{ kind: "poll", target: "", count: 1, stack: frames(...run) }]).size, 0);
});

test("the event loop's own function never names a wait that a view asked for", () => {
  assert.equal(siteOf(frames("gpui_wgpu::renderer::present", "ardia_app_host::host_loop::fd_ready")), "gpui_wgpu::renderer::present");
  assert.equal(siteOf(frames("gpui_linux::x11::display::new", "<ardia_ui::View>::render_root", "ardia_app_host::host_loop::fd_ready")), "gpui_linux::x11::display::new < <ardia_ui::View>::render_root");
});

test("only waits that depend on timing are left out, and each says why", () => {
  const wait = (kind, name) => ({ kind, target: "", count: 1, stack: frames(name) });
  const guard = "ardiacore::linux_hand_off::GuardProfile(int)";
  for (const one of [wait("lock", "ardia_app::a"), wait("sleep", guard), wait("pipe", "base::MessagePumpGlib::ScheduleWork()"), wait("file", "ardia_profile::platform::freeze::platform::reading")]) {
    assert.ok(whyLeftOut(one));
    assert.equal(listOf([one]).size, 0);
  }
  const views = "<gpui_linux::linux::x11::native_views::X11NativeViews>::";
  assert.ok(whyLeftOut(wait("poll", `${views}view_destroyed`)));
  assert.ok(whyLeftOut({ ...wait("poll", ""), stack: frames(`${views}parent_of`, "ardia_ui::window::native_views::release") }));
  assert.equal(whyLeftOut(wait("poll", `${views}parent_of`)), undefined);
  assert.ok(whyLeftOut({ ...wait("file", "ardia_app::a"), target: "/memfd:pool (deleted)" }));
  for (const one of [wait("file", guard), wait("sleep", "ardia_app::a"), wait("file", "ardia_app::a"), wait("pipe", "ardia_app::a"), wait("join", "ardia_app::a")]) {
    assert.equal(whyLeftOut(one), undefined);
    assert.equal(listOf([one]).size, 1);
  }
});

test("a new wait fails, and so does a listed one that is gone", () => {
  const wait = (name) => ({ kind: "file", target: "/a", count: 1, stack: frames(name) });
  const baseline = readBaseline("disk\tfile\tardia_app::a\ndisk\tfile\tardia_app::b\n");
  assert.deepEqual(checkBaseline(baseline, listOf([wait("ardia_app::a"), wait("ardia_app::b")])), { added: [], gone: [] });
  assert.deepEqual(checkBaseline(baseline, listOf([wait("ardia_app::a"), wait("ardia_app::c")])), { added: ["disk\tfile\tardia_app::c"], gone: ["disk\tfile\tardia_app::b"] });
  assert.throws(() => readBaseline("b\na\n"), /sorted/);
  assert.throws(() => readBaseline("a\na\n"), /sorted/);
  assert.throws(() => parseArgs(["check", "one.jsonl"]), /--baseline/);
});

test("names the compiler makes up don't change a line", () => {
  assert.equal(siteOf(frames("base::DoDeleteFile(int) [clone .llvm.5852818821589715821]")), "base::DoDeleteFile(int)");
  assert.equal(siteOf(frames("FcDirCacheProcess.llvm.15949932700537877032")), "FcDirCacheProcess");
  assert.equal(siteOf(frames("base::WorkSourceCheck(_GSource*) [clone .82b7ee5c53bfea88ecb8a08e991a75ab] [clone .cfi]")), "base::WorkSourceCheck(_GSource*)");
});

test("waiting for another thread is never mistaken for a lock and left out", () => {
  const futex = (...names) => ({ kind: "lock", call: "futex", target: "", count: 1, stack: frames(...names) });
  const answer = futex("<std::thread::thread::Thread>::park_timeout", "<std::sync::mpmc::Receiver<()>>::recv_timeout", "ardia_app::boot::shutdown::drain");
  for (const wait of [answer, futex("g_cond_wait", "g_thread_pool_push"), futex("libvulkan.so+0x12")]) assert.equal(kindOf(wait), "condition");
  for (const wait of [futex("<parking_lot::raw_mutex::RawMutex>::lock_slow", "ardia_app::a"), futex("<std::sys::sync::mutex::futex::Mutex>::lock_contended"), futex("partition_alloc::internal::SpinningMutex::AcquireSpinThenBlock()")]) assert.equal(kindOf(wait), "lock");
  assert.deepEqual([...listOf([{ ...answer, kind: kindOf(answer) }]).keys()], ["own thread\tcondition\tardia_app::boot::shutdown::drain"]);
});

test("a count takes in every wait below a function, and only when the stack is sure of it", () => {
  const wait = (count, ...names) => ({ count, stack: frames(...names) });
  const waits = [wait(3, "reply", "views::attach", "render_root"), wait(4, "reply", "views::attach"), wait(5, "reply", "~views::attach")];
  assert.equal(countAt(waits, ["views::attach"]), 7);
  assert.equal(countAt(waits, ["views::attach", "render_root"]), 3);
  assert.throws(() => parseArgs(["count", "a.jsonl"]), /--at/);
});
