import assert from "node:assert/strict";
import test from "node:test";

import { lineOf } from "../lib/tripwire-list.mjs";
import { byPlace, graphicsLibraries, readReviewed, sortWaits, verdict } from "./stall-app.mjs";

const steps = (...names) => names.map((step) => ({ step }));
const none = { bus: [], cut: [], unreviewed: [], xServer: 0 };
const whole = steps("window", "page", "asked", "sent", "handled", "released", "quit");
const wait = (kind, target = "", name = "ardia_app::keyring::ask") => ({ kind, call: "futex", target, count: 1, stack: [{ name, module: "ardia", guessed: false }] });

test("only a click sent into the stall and handled before its end passes", () => {
  assert.deepEqual(verdict(whole, none), { state: "pass" });
  assert.equal(verdict(steps("window"), none).state, "fail");
  assert.match(verdict(steps("page", "asked", "sent"), none).why, /never handled/);
  assert.match(verdict(steps("page", "asked", "sent", "released", "handled"), none).why, /only after the services answered/);
  assert.match(verdict(steps("page", "sent", "asked", "handled", "released"), none).why, /before the stall began/);
});

test("a run in which nothing was asked proves nothing, rather than passing or failing", () => {
  assert.equal(verdict(steps("window", "page", "sent", "handled", "released"), none).state, "unproven");
});

test("a wait on a silent bus fails a run whose click was handled in time", () => {
  const sorted = sortWaits([wait("poll", "socket:/tmp/a +more")], ["/tmp/a"], {});
  assert.equal(sorted.bus.length, 1);
  assert.equal(verdict(whole, sorted).state, "fail");
});

test("waiting for a thread that may be the one stuck on the bus never passes until it is reviewed", () => {
  for (const kind of ["condition", "semaphore", "join", "lock", "poll", "sleep", "pipe"]) {
    const sorted = sortWaits([wait(kind)], ["/tmp/a"], {});
    assert.equal(sorted.unreviewed.length, 1, kind);
    assert.equal(verdict(whole, sorted).state, "unproven", kind);
    assert.deepEqual(sortWaits([wait(kind)], ["/tmp/a"], { [lineOf(wait(kind))]: "why" }), none, kind);
  }
});

test("a poll whose list was cut is unknown, not clean", () => {
  const sorted = sortWaits([wait("poll", "socket:/tmp/x11 +more")], ["/tmp/a"], {});
  assert.equal(sorted.cut.length, 1);
  assert.equal(verdict(whole, sorted).state, "unproven");
});

test("every reviewed wait says why it can't depend on a service", () => {
  for (const [line, why] of Object.entries(readReviewed())) assert.ok(why.length > 20, line);
});

test("a wait left out of the baseline because it varies between runs still has to be reviewed here", () => {
  const left = [wait("pipe", "", "base::MessagePumpGlib::ScheduleWork()"), wait("lock")];
  assert.equal(sortWaits(left, ["/tmp/a"], {}).unreviewed.length, left.length);
});

test("a result names the graphics libraries, since installing one changes what launch waits on", () => {
  assert.deepEqual(graphicsLibraries([{ path: "/usr/lib/libEGL.so.1" }, { path: "/opt/ardia/ardia" }, { path: "/usr/lib/libEGL.so.1" }]), ["libEGL.so.1"]);
});

test("a wait that names only the X server isn't one for a thread, but one that names anything else too still is", () => {
  const display = "socket:@/tmp/.X11-unix/X99";
  assert.deepEqual(sortWaits([wait("poll", display)], ["/tmp/a"], {}), { ...none, xServer: 1 });
  for (const target of [`${display} pipe:[1]`, `${display} +more`, ""]) {
    const { xServer, cut, unreviewed } = sortWaits([wait("poll", target)], ["/tmp/a"], {});
    assert.deepEqual([xServer, cut.length + unreviewed.length], [0, 1], target);
  }
});

test("the same wait seen through many stacks is one place to review", () => {
  assert.deepEqual(byPlace([wait("lock"), wait("lock"), wait("join")]).map(({ count }) => count), [2, 1]);
});
