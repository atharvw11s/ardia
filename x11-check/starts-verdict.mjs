import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const out = process.argv[2];
const rows = [1, 2, 3].flatMap((lane) => (existsSync(join(out, String(lane), "results.json")) ? JSON.parse(readFileSync(join(out, String(lane), "results.json"), "utf8")) : []));
const median = (sorted) => (sorted.length ? Math.round((sorted[Math.floor((sorted.length - 1) / 2)] + sorted[Math.floor(sorted.length / 2)]) / 2) : "?");
const shape = (order) => order.split("; ").filter((step) => step.startsWith("#")).map((step) => step.replace(/^#\d+ \d+ms /, "")).join(" > ");
const parts = [];
let ran = 0;
let missed = 0;
for (const side of ["with", "without"]) {
  const mine = rows.filter((row) => row.side === side);
  const count = (verdict) => mine.filter((row) => row.verdict === verdict).length;
  const shown = mine.filter((row) => row.verdict === "PASS");
  ran += shown.length + count("MISS");
  missed = Math.max(missed, count("MISS"));
  for (const [name, key] of [["launch", "launch"], ["tab opened", "tab"]]) {
    const times = shown.map((row) => row[key]).sort((a, b) => a - b);
    console.log(`${side}: C on screen, from ${name}: median ${median(times)} ms, slowest 5 ${times.slice(-5).reverse().join(", ")} ms, fastest ${times[0] ?? "?"} ms`);
  }
  const orders = new Map();
  for (const row of mine) if (row.order) (orders.get(shape(row.order)) ?? orders.set(shape(row.order), []).get(shape(row.order))).push(row.verdict);
  for (const [order, verdicts] of [...orders].sort((a, b) => b[1].length - a[1].length)) console.log(`${side}: ${verdicts.length} starts, ${verdicts.filter((v) => v === "MISS").length} misses: ${order}`);
  for (const row of mine) if (row.verdict === "NOT RUN") console.log(`${side}: NOT RUN ${row.id} round ${row.round}: ${row.error}`);
  const launches = shown.map((row) => row.launch).sort((a, b) => a - b);
  parts.push(`${side}: on screen ${shown.length}, MISSED ${count("MISS")}, NOT RUN ${120 - shown.length - count("MISS")} of 120, median ${median(launches)} ms, slowest ${launches.at(-1) ?? "?"} ms`);
}
console.log(`VERDICT ${ran === 240 ? "complete" : missed >= 4 ? "stopped early after 4 misses on one side" : "INCOMPLETE"} | ${parts.join(" | ")}`);
