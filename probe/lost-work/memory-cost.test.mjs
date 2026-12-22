import assert from "node:assert/strict";
import { test } from "node:test";

import { MIX, pagesFor, parseProcesses, side, summary, totals } from "./memory-cost.mjs";
import { startPages } from "./pages.mjs";
import { FakeApp } from "./memory-saver.test.mjs";

const process = (pid, exe, command, body) => `== ${pid}\n${exe}\n${command}\n${body}\n`;
const kb = (pss, swap = 0) => `Pss:   ${pss} kB\nPss_Anon: 5 kB\nSwapPss:  ${swap} kB`;

test("only Ardia's own processes count, and an unreadable one gives no number", () => {
  const text = process(1, "/w/app/lib/ardia/ardia", "ardia --no-onboarding", kb(204800)) + process(2, "/w/app/lib/ardia/ardia", "ardia --type=renderer --x", kb(40960, 1024)) +
    process(3, "/w/app/lib/ardia/ardia", "ardia --type=renderer --extension-process", kb(10240)) + process(4, "/usr/bin/Xvfb", "Xvfb :99", kb(999999)) + process(5, "/w/app/lib/ardia/ardia", "ardia --type=zygote", kb(1024));
  const rows = parseProcesses(text, "/w/app/lib/ardia");
  assert.deepEqual(rows.map(({ type }) => type), ["browser", "renderer", "renderer", "zygote"]);
  assert.deepEqual(totals(rows), { total: 252, renderers: 41, rendererCount: 1, processes: 4 });
  assert.throws(() => totals(parseProcesses(process(1, "/w/app/lib/ardia/ardia", "ardia", ""), "/w/app")), /1 of 1 processes had no readable memory/);
  assert.throws(() => totals([]), /0 of 0/);
});

test("the mix is the one that was asked for", () => {
  const pages = pagesFor(4);
  assert.equal(pages.length, 20);
  const count = (kind) => MIX.filter((one) => one === kind).length;
  assert.deepEqual(["socket", "closedSocket", "untouched", "form"].map(count), [6, 3, 3, 1]);
  assert.equal(new Set(pages.map(({ name }) => name)).size, 20);
});

const drive = async (sleeps, extra = {}) => {
  const pages = pagesFor(4);
  const server = await startPages(pages, { updateMs: 30 });
  const app = new FakeApp({ sleeps: (name) => !name.startsWith("newest") && sleeps(name) });
  const read = () => [{ type: "browser", pss: 102400, swap: 0 }, ...app.rows.filter(({ asleep }) => !asleep).map(() => ({ type: "renderer", pss: 20480, swap: 0 }))];
  try {
    return await side(app, pages, server, { settleMs: 200, floorMs: 100, limitMs: 4_000, pollMs: 20, read, ...extra });
  } finally {
    for (const tab of app.rows) if (tab.page) app.discard(tab);
    await server.close();
  }
};

test("both builds are compared after the sleeps have stopped", async () => {
  const [without, fixed] = await Promise.all([drive(() => true), drive((name) => !/^(socket|form)/.test(name))]);
  assert.equal(without.settled && fixed.settled, true);
  assert.equal(without.awake.length, 4);
  assert.equal(fixed.awake.length, 11);
  assert.equal(without.before.total, 500);
  const text = summary([{ without, with: fixed }, { without, with: fixed }, { without, with: fixed }], 4).join("\n");
  assert.match(text, /WITHOUT {2}tabs awake 4, 4, 4 of 20; .*after the sleeps 180 MiB \(180, 180, 180\)/);
  assert.match(text, /COST .*140 MiB \(140, 140, 140\); extra tabs awake per round: 7, 7, 7/);
  assert.match(text, /PER TAB {2}20 MiB/);
});

test("the same tabs awake in both gives no cost per tab, and sleeps that never stop aren't settled", async () => {
  const same = await drive(() => true);
  assert.match(summary([{ without: same, with: same }], 4).join("\n"), /PER TAB {2}no number/);
  assert.equal((await drive(() => true, { limitMs: 50 })).settled, false);
});
