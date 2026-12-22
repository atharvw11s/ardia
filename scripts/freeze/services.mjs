import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const ROOT = fileURLToPath(new URL("../..", import.meta.url));
export const WAITS = new Set(["worker", "async", "main", "untraced"]);

const TALKS_DBUS = /\b(zbus|ashpd|oo7|dbus_utils|dbus_thread_linux|dbus::Bus|g_dbus_\w+)\b/;
const SOURCES = ["crates/*.rs", "third_party/gpui/gpui_linux/src/*.rs", "engine/*/src/*.cc", "engine/*/src/*.h"];
const NOT_THE_APP = /(^|\/)tests?(\/|\.rs$)|_tests?\.(rs|cc)$|\/platform\/private_bus\.rs$|\/logging\.rs$/;

export function readTable() {
  return JSON.parse(readFileSync(new URL("./services.json", import.meta.url), "utf8"));
}

export function appSources(root = ROOT) {
  const listed = spawnSync("git", ["ls-files", "--", ...SOURCES], { cwd: root, encoding: "utf8", maxBuffer: 64 << 20 });
  if (listed.status !== 0) throw new Error(listed.stderr);
  return listed.stdout.split("\n").filter((path) => path && !NOT_THE_APP.test(path));
}

export function productionCode(text) {
  const tests = text.search(/^#\[cfg\(test\)\]\n(#\[[^\n]*\]\n)*mod \w+ \{/m);
  return tests < 0 ? text : text.slice(0, tests);
}

export function filesTalkingDbus(paths, read) {
  return paths.filter((path) => TALKS_DBUS.test(productionCode(read(path)))).sort();
}

export function tableProblems(table, found) {
  const problems = [];
  const listed = new Map();
  const names = new Map();
  let untraced = 0;
  for (const service of table.services) {
    if (!service.standIn && !service.noStandIn) problems.push(`${service.id} has neither a stand-in nor a reason for having none`);
    for (const name of service.standIn?.names ?? []) {
      if (names.has(name)) problems.push(`${name} is in both ${names.get(name)} and ${service.id}`);
      names.set(name, service.id);
    }
    for (const [file, { waits, finding }] of Object.entries(service.files)) {
      if (listed.has(file)) problems.push(`${file} is in both ${listed.get(file)} and ${service.id}`);
      listed.set(file, service.id);
      if (!WAITS.has(waits)) problems.push(`${file} waits on "${waits}"; use one of ${[...WAITS].join(", ")}`);
      if (waits === "main" && !finding) problems.push(`${file} waits on the main thread and names no finding`);
      if (waits === "untraced") untraced += 1;
    }
  }
  for (const file of found) if (!listed.has(file)) problems.push(`${file} talks to a service over D-Bus and has no row in scripts/freeze/services.json`);
  for (const file of listed.keys()) if (!found.includes(file)) problems.push(`${file} is listed but doesn't talk to a service over D-Bus any more`);
  if (untraced !== table.untracedAtMost) problems.push(`${untraced} files are untraced and untracedAtMost says ${table.untracedAtMost}; it only goes down`);
  return problems;
}

export function namesOn(table, bus) {
  return table.services.flatMap((service) => (service.standIn?.bus === bus ? service.standIn.names : []));
}
