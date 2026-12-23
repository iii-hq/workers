// The observer must be active before the write. The event and the reply
// can arrive in either order. Python checks storage and stale edits next.
import assert from "node:assert/strict";

const [, , url, previous] = process.argv;
const version = Number(previous) + 1;
const source = "voice::on-settings-changed";
const target = "test::speech-change";
const observer = crypto.randomUUID();
const write = crypto.randomUUID();
const register = crypto.randomUUID();
const socket = new WebSocket(url);
const send = (message) => socket.send(JSON.stringify(message));
let sent = false;
let saved = false;
let observed = false;
const deadline = setTimeout(() => {
  throw new Error(`Preset test timed out (sent=${sent}, saved=${saved}, observed=${observed})`);
}, 15000);

socket.addEventListener("message", ({ data }) => {
  const msg = JSON.parse(data);
  if (msg.type === "workerregistered") {
    send({
      type: "invokefunction", function_id: "engine::workers::register", invocation_id: register,
      namespace: "default", data: { runtime: "node", name: "voice-test", namespace: "default", pid: process.pid },
    });
  } else if (msg.type === "invocationresult" && msg.invocation_id === register) {
    assert.ok(!msg.error, JSON.stringify(msg.error));
    send({ type: "registerfunction", id: target, request_format: null, response_format: null });
    send({
      type: "observe", id: observer,
      source: { function_id: source }, target: { function_id: target },
    });
  } else if (msg.type === "observeresult" || msg.type === "observerstatechanged") {
    assert.equal(msg.id, observer);
    assert.ok(["active", "pending"].includes(msg.state), JSON.stringify(msg));
    if (sent || msg.state !== "active") return;
    sent = true;
    send({
      type: "invokefunction", function_id: "voice::presets::set", invocation_id: write,
      namespace: "default",
      data: { id: "test", preset: { chain: [{ model: "test-model" }] }, if_version: Number(previous) },
    });
  } else if (msg.type === "invocationresult" && msg.invocation_id === write) {
    assert.ok(!msg.error, JSON.stringify(msg.error));
    assert.equal(msg.result.version, version);
    saved = true;
  } else if (msg.type === "invokefunction" && msg.function_id === target) {
    assert.ok(sent);
    assert.equal(msg.data.observer_id, observer);
    assert.equal(msg.data.function_id, source);
    assert.equal(msg.data.status, "success");
    assert.equal(msg.data.output.version, version);
    send({ type: "invocationresult", function_id: target, invocation_id: msg.invocation_id, result: null });
    observed = true;
  }
  if (saved && observed) {
    clearTimeout(deadline);
    socket.close();
  }
});
