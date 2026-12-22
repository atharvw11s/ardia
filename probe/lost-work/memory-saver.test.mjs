import assert from "node:assert/strict";
import { after, describe, test } from "node:test";
import vm from "node:vm";

import { doneColour, startColour } from "./pages.mjs";
import { SUBJECTS, colourArea, expected, keptOnMaximum, parseArgs, pause, run, sleepReasons, verdictOf } from "./memory-saver.mjs";

const PROTECTED = new Set(["edit", "receipt", "socket", "lock", "download"]);

export class FakeApp {
  constructor({ sleeps, sleepAfterMs = 150, deafMs = 0, menuSleeps = true }) {
    Object.assign(this, { sleeps, sleepAfterMs, deafMs, menuSleeps });
    this.rows = [];
    this.held = new Map();
    this.storage = new Map();
    this.lines = "";
    this.stucks = [];
    this.next = 0;
  }
  async load(tab, method = "GET", path = new URL(tab.url).pathname) {
    const origin = new URL(tab.url).origin;
    const answer = await fetch(origin + path, { method });
    const html = await answer.text();
    const colour = /background: rgb\((.*?)\)/.exec(html)[1].split(",").map(Number);
    const doneAs = [.../background: rgb\((.*?)\)/g[Symbol.matchAll](html)][1][1].split(",").map(Number);
    const page = { listeners: {}, timers: [], sockets: [], aborts: [], used: false, dead: false };
    const app = this;
    const listen = (type, handler) => (page.listeners[type] ??= []).push(handler);
    const document = {
      get visibilityState() { return app.active === tab.id ? "visible" : "hidden"; },
      body: { className: /<body class="(.*?)"/.exec(html)[1] },
      addEventListener: listen,
      getElementById: () => ({ addEventListener: (_, handler) => (page.press = handler) }),
      createElement: () => ({ click() { const stop = new AbortController(); page.aborts.push(stop); fetch(origin + this.href, { signal: stop.signal }).then(async (got) => { for await (const _ of got.body); }).catch(() => {}); } }),
    };
    const context = {
      document, console, location: { host: new URL(origin).host }, crypto, Uint8Array, JSON, Promise, addEventListener: listen,
      localStorage: { getItem: (key) => app.storage.get(key) ?? null, setItem: (key, value) => app.storage.set(key, value) },
      requestAnimationFrame: (run) => setTimeout(run, 1),
      setInterval: (run, ms) => page.timers.push(setInterval(run, Math.min(ms, 20))),
      fetch: (target, init = {}) => { const stop = new AbortController(); if (target.startsWith("/upload")) page.aborts.push(stop); return page.dead ? new Promise(() => {}) : fetch(origin + target, { ...init, signal: target.startsWith("/upload") ? stop.signal : undefined }); },
      WebSocket: class { constructor(url) { const real = new WebSocket(url); page.sockets.push(real); return real; } },
      navigator: { userActivation: { get hasBeenActive() { return page.used; } }, locks: { request: (name, run) => { app.held.set(name, page); run(); }, query: async () => ({ held: [...app.held.keys()].map((name) => ({ name })) }) } },
    };
    page.colours = () => (document.body.className === "done" ? doneAs : colour);
    page.form = html.includes('type="submit"');
    tab.page = page;
    vm.runInNewContext(/<script>([\s\S]*)<\/script>/.exec(html)[1], context);
  }
  discard(tab) {
    const { page } = tab;
    page.dead = true;
    page.timers.forEach(clearInterval);
    page.sockets.forEach((socket) => socket.close());
    page.aborts.forEach((stop) => stop.abort());
    for (const [name, owner] of this.held) if (owner === page) this.held.delete(name);
    tab.page = null;
    tab.asleep = true;
  }
  async show(id) {
    const was = this.rows.find((tab) => tab.id === this.active);
    this.active = id;
    if (was && was.id !== id) {
      was.hiddenAt = Date.now();
      was.page?.listeners.visibilitychange?.forEach((run) => run());
    }
    const now = this.rows.find((tab) => tab.id === id);
    if (now.asleep) {
      now.asleep = false;
      if (now.posted) { now.title = "Confirm Form Resubmission"; now.page = null; }
      else await this.load(now);
    } else now.page?.listeners.visibilitychange?.forEach((run) => run());
  }
  check() {}
  note() {}
  log() { return this.lines; }
  async open(url) {
    const tab = { id: `tab-${++this.next}`, url, name: url.split("/").pop() };
    this.rows.push(tab);
    const was = this.rows.find((other) => other.id === this.active);
    this.active = tab.id;
    if (was) { was.hiddenAt = Date.now(); was.page?.listeners.visibilitychange?.forEach((run) => run()); }
    await this.load(tab);
    return tab.id;
  }
  async activate(id) { await this.show(id); }
  async reload(id) {
    const tab = this.rows.find((row) => row.id === id);
    this.discard(tab);
    tab.asleep = false;
    if (this.losesDrafts) this.storage.clear();
    await this.load(tab);
  }
  capture() {
    const [r, g, b] = this.rows.find((tab) => tab.id === this.active).page?.colours() ?? [255, 255, 255];
    const pixels = Buffer.alloc(300 * 300 * 3);
    for (let at = 0; at < pixels.length; at += 3) pixels.set([r, g, b], at);
    return { width: 300, height: 300, pixels };
  }
  async click() {
    const tab = this.rows.find((row) => row.id === this.active);
    const press = async () => {
      if (!tab.page) return;
      tab.page.used = true;
      if (tab.page.form) { const used = true; tab.posted = true; await this.load(tab, "POST", `/receipt/${tab.name}`); tab.page.used = used; }
      else tab.page.press({ isTrusted: true, preventDefault() {} });
    };
    if (this.deafMs && tab.name.startsWith("front") && (this.fronts = (this.fronts ?? 0) + 1) === 4) { setTimeout(press, this.deafMs); return; }
    await press();
  }
  async tabs() {
    for (const tab of this.rows) {
      const due = tab.page && !tab.name.startsWith("front") && tab.id !== this.active && Date.now() - tab.hiddenAt > this.sleepAfterMs;
      if (due && this.sleeps(tab.name)) {
        this.discard(tab);
        this.lines += `[2026 \x1b[34mDEBUG\x1b[0m ardia_app::tab_lifecycle] ${tab.id} slept: more tabs were awake than Memory Saver keeps\n`;
      }
    }
    return this.rows.map((tab) => ({ id: tab.id, page: tab.asleep ? "asleep" : "loaded", title: tab.title ?? tab.name }));
  }
  async sleep(id) {
    const tab = this.rows.find((row) => row.id === id);
    if (this.menuSleeps) this.discard(tab);
    return this.menuSleeps ? "asleep" : "refused";
  }
  async shot() {}
  async stuck(beat) { this.stucks.push(beat); }
}

async function drive(fake, extra = {}) {
  const lines = [];
  const result = await run(fake, { waitMs: 3_000, beatMs: 40, keep: 4, print: (line) => lines.push(line), note() {}, settleMs: 300, pollMs: 20, answerMs: 300, menuMs: 300, updateMs: 30, stepMs: 20, ...extra });
  const verdicts = Object.fromEntries(lines.map((line) => /^(KEPT|LOST|SAFE|GONE|SLEPT|AWAKE)\s+(\S+)/.exec(line)).filter(Boolean).map(([, verdict, name]) => [name, verdict]));
  for (const tab of fake.rows) if (tab.page) fake.discard(tab);
  return { ...result, lines, verdicts, text: lines.join("\n") };
}

describe("a run against a stand-in app", { concurrency: true }, () => {
test("a build without the fix loses every page", async () => {
  const seen = await drive(new FakeApp({ sleeps: () => true }), { expect: "lost" });
  for (const { name } of SUBJECTS) assert.equal(seen.verdicts[name], name === "draft" ? "SAFE" : "LOST", seen.text);
  assert.match(seen.text, /SAFE {2}draft .*as expected\n +page: +(\w+) "restored" -> (?!\1)\w+ "restored"; someone had used it: no\n +before the return: tab asleep/);
  assert.equal(seen.verdicts["menu-socket"], "SLEPT");
  assert.equal(seen.code, 0, seen.text);
  assert.match(seen.text, /LOST {2}edit .*as expected\n +page: +(\w+) "edited" -> (?!\1)\w+ "start"; someone had used it: yes/);
  assert.match(seen.text, /LOST {2}receipt [\s\S]*?no answer, the tab shows "Confirm Form Resubmission"[\s\S]*?after the return: +server saw GET 1, POST 1/);
  assert.match(seen.text, /LOST {2}socket [\s\S]*?before the return: tab asleep; server saw GET 1, POST 0, socket closed/);
  assert.match(seen.text, /LOST {2}lock [\s\S]*?lock gone/);
  assert.match(seen.text, /LOST {2}untouched [\s\S]*?someone had used it: no/);
  assert.match(seen.text, /upload without the brake: .*cut off at \d+ of 16777216/);
  assert.match(seen.text, /Ardia said: slept: more tabs were awake than Memory Saver keeps/);
  assert.equal(seen.verdicts["menu-receipt"], "SLEPT");
  assert.match(seen.text, /SLEPT menu-receipt [\s\S]*?server saw GET 1, POST 1\n +opened again: \w+ "receipt" -> no answer, the tab shows "Confirm Form Resubmission"/);
  for (const { name } of SUBJECTS) assert.match(seen.text, new RegExp(`^\\| ${name} \\| this build \\| slept \\| (lost|still there)`, "m"));
  assert.match(seen.text, /^\| receipt \| this build \| slept \| lost: the page didn't come back by itself \| slept: more tabs/m);
  assert.match(seen.text, /^\| draft \| this build \| slept \| still there \|/m);
  assert.match(seen.text, /^\| menu-socket \| this build \| slept \| lost \| none logged \| yes \|$/m);
  assert.match(seen.text, /^\| menu-receipt \| this build \| slept \| lost: /m);
  assert.match(seen.text, /^\| draft, after Ardia restarts \| this build \| not tested/m);
});

test("a build with the fix keeps the pages in use and still puts the ordinary ones to sleep", async () => {
  const seen = await drive(new FakeApp({ sleeps: (name) => !PROTECTED.has(name) }), { expect: "kept" });
  for (const { name } of SUBJECTS) assert.equal(seen.verdicts[name], name === "draft" ? "SAFE" : PROTECTED.has(name) ? "KEPT" : "LOST", seen.text);
  assert.equal(seen.code, 0, seen.text);
  assert.match(seen.text, /KEPT {2}edit .*\n +page: +(\w+) "edited" -> \1 "edited"/);
  assert.match(seen.text, /KEPT {2}socket [\s\S]*?socket open/);
  assert.match(seen.text, /KEPT {2}lock [\s\S]*?lock still held/);
  assert.match(seen.text, /KEPT {2}download [\s\S]*?still open/);
  assert.match(seen.text, /^\| edit \| this build \| stayed awake \| still there \| none logged \| yes \|$/m);
  assert.match(seen.text, /^\| upload \| this build \| slept \| lost \| .* \| record only \|$/m);
});

test("one page that is lost, or one that wrongly stays awake, fails a run that expects the fix", async () => {
  const lost = await drive(new FakeApp({ sleeps: (name) => !PROTECTED.has(name) || name === "lock" }), { expect: "kept" });
  assert.equal(lost.code, 1);
  assert.match(lost.text, /LOST {2}lock .*NOT AS EXPECTED: wanted kept/);
  const awake = await drive(new FakeApp({ sleeps: (name) => !PROTECTED.has(name) && name !== "untouched" }), { expect: "kept" });
  assert.equal(awake.code, 1);
  assert.match(awake.text, /KEPT {2}untouched .*NOT AS EXPECTED: wanted lost/);
  const menu = await drive(new FakeApp({ sleeps: (name) => !name.startsWith("menu"), menuSleeps: false }), { expect: "lost" });
  assert.equal(menu.code, 1);
  assert.equal(menu.verdicts["menu-socket"], "AWAKE");
  assert.equal(menu.verdicts["menu-receipt"], "AWAKE");
  assert.match(menu.text, /^\| menu-socket \| this build \| stayed awake \| still there \| none logged \| NO \|$/m);
});

test("an upload that is kept finishes once the brake is off", async () => {
  const seen = await drive(new FakeApp({ sleeps: (name) => !PROTECTED.has(name) && name !== "upload" }), { expect: "kept" });
  assert.equal(seen.verdicts.upload, "KEPT");
  assert.match(seen.text, /upload without the brake: .*complete at 16777216 of 16777216/);
  assert.equal(seen.code, 0);
});

test("a draft that is gone after the sleep fails the run", async () => {
  const fake = new FakeApp({ sleeps: () => true });
  const discard = fake.discard.bind(fake);
  fake.discard = (tab) => {
    discard(tab);
    if (tab.name === "draft" && tab.slept) fake.storage.clear();
    tab.slept = true;
  };
  const seen = await drive(fake, { expect: "lost" });
  assert.equal(seen.verdicts.draft, "GONE", seen.text);
  assert.equal(seen.code, 1);
});

test("a draft page that can't be set up is skipped and the rest still counts", async () => {
  const fake = new FakeApp({ sleeps: () => true });
  fake.losesDrafts = true;
  const seen = await drive(fake, { expect: "lost" });
  assert.match(seen.text, /SKIPPED draft: a plain reload already lost its draft/);
  assert.equal(seen.verdicts.draft, undefined);
  assert.equal(seen.verdicts.edit, "LOST");
  assert.equal(seen.code, 0);
});

test("nothing is proven when the ordinary pages never sleep", async () => {
  const seen = await drive(new FakeApp({ sleeps: () => false }), { expect: "kept", waitMs: 400 });
  assert.equal(seen.code, 3);
  assert.match(seen.text, /NO RESULT {2}not every ordinary page went to sleep/);
});

test("a window that stops answering is seen by the next click, once", async () => {
  const fake = new FakeApp({ sleeps: () => true, deafMs: 200 });
  const seen = await drive(fake, { expect: "lost", watchMs: 600 });
  assert.ok(seen.missed >= 1, seen.text);
  assert.equal(fake.stucks.length, 1);
  assert.match(seen.text, /CLICKS .*the next one was due \d+ times before the last was handled/);
  const calm = await drive(new FakeApp({ sleeps: () => true }), { expect: "lost", watchMs: 200 });
  assert.equal(calm.missed, 0);
  assert.match(calm.text, /each handled before the next was due/);
});

test("the small rules", () => {
  assert.deepEqual([8, 16, 32, 64].map((gib) => keptOnMaximum(gib * 1024 ** 3)), [4, 4, 8, 8]);
  assert.equal(verdictOf({ before: { id: "a" }, answer: null }), "lost");
  assert.equal(verdictOf({ before: { id: "a" }, answer: { id: "b", state: "edited" } }), "lost");
  assert.equal(verdictOf({ before: { id: "a" }, answer: { id: "a", state: "start" } }), "kept");
  assert.equal(expected("must sleep", "kept"), "lost");
  assert.equal(expected("record only", "kept"), null);
  assert.equal(expected("draft must survive", "any"), "safe");
  assert.deepEqual(sleepReasons("x t1 stays awake: it's busy\n").get("t1"), ["stays awake: it's busy"]);
  const colours = Array.from({ length: 30 }, (_, index) => [startColour(index), doneColour(index)]).flat();
  for (const [a, one] of colours.entries()) for (const [b, two] of colours.entries()) if (a < b) assert.ok(one.some((part, i) => Math.abs(part - two[i]) > 12), `${one} and ${two}`);
  assert.equal(colourArea({ width: 300, height: 300, pixels: Buffer.alloc(300 * 300 * 3) }, [255, 0, 0]), null);
  assert.throws(() => parseArgs(["--out", "x"]), /--app or --package/);
  assert.equal(parseArgs(["--app", "a", "--out", "b", "--env", "A=b=c"]).env.A, "b=c");
});
});

after(() => pause(50));
