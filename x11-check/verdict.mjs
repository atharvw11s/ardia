import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const [out, tests] = process.argv.slice(2);
const WMS = ["openbox", "xfwm4", "metacity", "none"];
const X11 = 21;
const XWAYLAND = 13;
const BAR = /Ctrl\+[LT],|Ctrl\+L after|held key|Korean|bar open|XWayland: (click-C-)?bar-open|right-click-C-bar-open/;
const changed = [];
const read = (name) => (existsSync(join(out, name)) ? JSON.parse(readFileSync(join(out, name), "utf8")) : []);
const checks = new Map();
const add = (id, side, verdict) => {
  const both = checks.get(id) ?? { with: [], without: [] };
  both[side].push(verdict);
  checks.set(id, both);
};
for (const wm of WMS) for (const side of ["with", "without"]) for (const row of read(`${side}-${wm}.json`)) add(`X11 ${wm}: ${row.name}`, side, row.verdict);
const xwayland = read("results.json");
for (const row of xwayland) if (row.side !== "control") add(`XWayland: ${row.id}`, row.side, row.verdict);
const missing = [];
for (const wm of WMS) {
  const found = [...checks.keys()].filter((id) => id.startsWith(`X11 ${wm}:`)).length;
  if (found !== X11) missing.push(`X11 ${wm} has ${found} of ${X11} checks`);
}
const found = [...checks.keys()].filter((id) => id.startsWith("XWayland:")).length;
if (found !== XWAYLAND) missing.push(`XWayland has ${found} of ${XWAYLAND} checks`);
const control = xwayland.filter((row) => row.side === "control");
if (control.length !== 6 || control.some((row) => row.verdict !== "PASS")) missing.push(`the control passed ${control.filter((row) => row.verdict === "PASS").length} of 6`);
const passes = (list) => list.filter((verdict) => verdict === "PASS").length;
const sum = (list) => (!list.length || list.includes("NOT RUN") ? "NOT RUN" : passes(list) === list.length ? "PASS" : "FAIL") + ` ${passes(list)}/${list.length}`;
const worse = [];
const goals = [];
const parts = [];
for (const [id, both] of checks) {
  const [now, before] = [sum(both.with), sum(both.without)];
  parts.push(`${id}: with=${now}, without=${before}`);
  if (now.startsWith("NOT RUN") || before.startsWith("NOT RUN")) missing.push(id);
  else if (passes(both.with) / both.with.length < passes(both.without) / both.without.length) worse.push(id);
  if (BAR.test(id) && !now.startsWith("PASS")) goals.push(id);
  if (!BAR.test(id) && passes(both.with) / both.with.length !== passes(both.without) / both.without.length) changed.push(id);
}
const lines = tests ? tests.split("\n").filter(Boolean) : [];
for (const line of lines) if (/=(FAIL|NOT PROVEN)\b/.test(line)) (line.includes("NOT PROVEN") ? missing : goals).push(line);
for (const part of parts) console.log(part);
const list = (name, items) => `${name}: ${items.length ? items.join("; ") : "none"}`;
console.log(`VERDICT ${missing.length ? "INCOMPLETE" : worse.length || goals.length ? "FAIL" : "PASS"} | ${[list("worse with the change", worse), list("goals missed", goals), list("changed outside the bar", changed), list("not run", missing), ...lines, ...parts].join(" | ")}`);
