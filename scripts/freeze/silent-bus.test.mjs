import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import test from "node:test";

import { CALL, decode, encode, messageLength } from "./dbus-wire.mjs";
import { BusClient, SilentServices, socketOf, startPrivateBus } from "./silent-bus.mjs";

const NAME = "dev.ardia.Silent";
const ASK = { destination: NAME, path: "/a", interface: "dev.ardia.Question", member: "Ask" };
const noDaemon = !process.env.CI && spawnSync("dbus-daemon", ["--version"]).error ? "dbus-daemon isn't installed here; CI runs it" : false;

test("a message survives the wire whole, and a part of one is not read as a message", () => {
  const sent = encode({ type: CALL, serial: 7, fields: { ...ASK, sender: ":1.5" }, body: [["s", "né"], ["u", 4_000_000_000]] });
  for (let length = 0; length < sent.length; length += 1) assert.equal(messageLength(sent.subarray(0, length)), null);
  assert.equal(messageLength(Buffer.concat([sent, sent])), sent.length);
  const { body, ...read } = decode(sent);
  assert.deepEqual(read, { type: CALL, flags: 0, serial: 7, ...ASK, sender: ":1.5", signature: "su" });
  assert.equal(body.toString("utf8", 4, 7), "né");
  assert.equal(body.readUInt32LE(8), 4_000_000_000);
});

test("a bus address names its socket, in a file or without one", () => {
  assert.equal(socketOf("unix:path=/tmp/a%20b,guid=1"), "/tmp/a b");
  assert.equal(socketOf("tcp:host=x;unix:abstract=/tmp/c,guid=1"), "\0/tmp/c");
  assert.throws(() => socketOf("tcp:host=x"), /no unix socket/);
});

test("a silent service takes a question and answers only once released", { skip: noDaemon }, async (t) => {
  const bus = await startPrivateBus();
  t.after(() => bus.stop());
  const silent = await SilentServices.start(bus.address, [NAME, "dev.ardia.Unasked"]);
  t.after(() => silent.close());
  const asker = await BusClient.connect(bus.address);
  t.after(() => asker.close());

  const order = [];
  const answer = asker.call(ASK).catch((error) => order.push(`answered: ${error.message}`));
  const held = await silent.asked(NAME);
  assert.equal(held.member, "dev.ardia.Question.Ask");
  assert.equal(silent.holding().length, 1);
  assert.equal(silent.holding("dev.ardia.Unasked").length, 0);
  await asker.call({ destination: "org.freedesktop.DBus", path: "/org/freedesktop/DBus", interface: "org.freedesktop.DBus", member: "GetId" });
  order.push("the asker did something else");
  silent.release();
  await answer;
  assert.deepEqual(order, ["the asker did something else", "answered: org.freedesktop.DBus.Error.Failed"]);
  assert.equal(silent.holding().length, 0);
  await assert.rejects(asker.call(ASK), /Failed/, "a question after the release is answered at once");
});

test("a name somebody already owns is an error, not a stand-in that is never asked", { skip: noDaemon }, async (t) => {
  const bus = await startPrivateBus();
  t.after(() => bus.stop());
  const first = await SilentServices.start(bus.address, [NAME]);
  t.after(() => first.close());
  await assert.rejects(SilentServices.start(bus.address, [NAME]), /already has an owner/);
});

test("the private bus starts no installed service, so nothing but a stand-in ever answers", { skip: noDaemon }, async (t) => {
  const bus = await startPrivateBus();
  t.after(() => bus.stop());
  const asker = await BusClient.connect(bus.address);
  t.after(() => asker.close());
  const list = { destination: "org.freedesktop.DBus", path: "/org/freedesktop/DBus", interface: "org.freedesktop.DBus", member: "ListActivatableNames" };
  const { body } = await asker.call(list);
  assert.deepEqual(body.toString("latin1").match(/[a-z]+(\.[A-Za-z0-9_]+)+/g), ["org.freedesktop.DBus"]);
  await assert.rejects(asker.call({ ...ASK, destination: "org.freedesktop.secrets" }), /ServiceUnknown/);
});
