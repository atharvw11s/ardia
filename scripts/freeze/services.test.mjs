import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

import { ROOT, appSources, filesTalkingDbus, namesOn, productionCode, readTable, tableProblems } from "./services.mjs";

const read = (path) => readFileSync(join(ROOT, path), "utf8");

test("every file that talks to a service over D-Bus has a row that says who waits", () => {
  assert.deepEqual(tableProblems(readTable(), filesTalkingDbus(appSources(), read)), []);
});

test("a missing row, a stale row, an unexplained wait and a new untraced file are all refused", () => {
  const row = (files, more = {}) => ({ id: "a", standIn: { bus: "session", names: ["org.a"] }, files, ...more });
  const table = (services, untracedAtMost = 0) => ({ untracedAtMost, services });
  const fine = row({ "a.rs": { waits: "worker" } });
  assert.deepEqual(tableProblems(table([fine]), ["a.rs"]), []);
  assert.match(tableProblems(table([fine]), ["a.rs", "b.rs"]).join(), /b\.rs talks to a service .* no row/);
  assert.match(tableProblems(table([fine]), []).join(), /a\.rs is listed but/);
  assert.match(tableProblems(table([row({ "a.rs": { waits: "main" } })]), ["a.rs"]).join(), /names no finding/);
  assert.match(tableProblems(table([row({ "a.rs": { waits: "untraced" } })]), ["a.rs"]).join(), /1 files are untraced/);
  assert.match(tableProblems(table([fine], 1), ["a.rs"]).join(), /only goes down/);
  assert.match(tableProblems(table([row({ "a.rs": { waits: "worker" } }, { standIn: null })]), ["a.rs"]).join(), /neither a stand-in nor a reason/);
  assert.match(tableProblems(table([fine, { ...fine, id: "b" }]), ["a.rs"]).join(), /in both a and b/);
});

test("a file counts for what the app runs, not for its tests", () => {
  const files = { "a.rs": "use zbus::Connection;", "b.rs": "fn x() {}\n#[cfg(test)]\nmod tests {\n    use zbus::Connection;\n}\n" };
  assert.deepEqual(filesTalkingDbus(Object.keys(files), (path) => files[path]), ["a.rs"]);
  assert.equal(productionCode("a\n#[cfg(test)]\nuse b;\nc"), "a\n#[cfg(test)]\nuse b;\nc");
});

test("the names on each bus come from the table", () => {
  assert.ok(namesOn(readTable(), "session").includes("org.freedesktop.secrets"));
  assert.ok(namesOn(readTable(), "system").includes("org.freedesktop.login1"));
});
