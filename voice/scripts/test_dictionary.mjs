// Run the built Voice worker on a fresh engine. A local router echoes the
// text as bytes so the voice::speak result shows what went to synthesis.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const [engineBin, voiceBin] = process.argv.slice(2).map((path) => resolve(path));

async function until(description, check) {
  const deadline = Date.now() + 15000;
  do {
    if (await check()) return;
    await delay(100);
  } while (Date.now() < deadline);
  throw new Error("Timed out waiting for " + description);
}

async function connect(url) {
  let socket;
  await until("engine", async () => {
    socket = new WebSocket(url);
    try {
      const [hello] = await once(socket, "message", { signal: AbortSignal.timeout(2000) });
      assert.equal(JSON.parse(hello.data).type, "workerregistered");
      return true;
    } catch {
      socket.close();
      return false;
    }
  });
  return socket;
}

function call(socket, id, data = {}) {
  return new Promise((resolve, reject) => {
    const invocation_id = crypto.randomUUID();
    const timer = setTimeout(() => reject(new Error("No reply from " + id)), 5000);
    function receive(event) {
      const msg = JSON.parse(event.data);
      if (msg.type !== "invocationresult" || msg.invocation_id !== invocation_id) return;
      clearTimeout(timer);
      socket.removeEventListener("message", receive);
      if (msg.error) reject(new Error(JSON.stringify(msg.error)));
      else resolve(msg.result);
    }
    socket.addEventListener("message", receive);
    socket.send(JSON.stringify({
      type: "invokefunction", invocation_id, function_id: id, namespace: "default", data,
    }));
  });
}

async function register(socket, name) {
  await call(socket, "engine::workers::register", {
    runtime: "node", name, namespace: "default", pid: process.pid,
  });
}

function serve(socket, id, handler) {
  socket.addEventListener("message", (event) => {
    const msg = JSON.parse(event.data);
    if (msg.type !== "invokefunction" || msg.function_id !== id) return;
    socket.send(JSON.stringify({
      type: "invocationresult", function_id: id, invocation_id: msg.invocation_id,
      result: handler(msg.data),
    }));
  });
  socket.send(JSON.stringify({
    type: "registerfunction", id, request_format: null, response_format: null,
  }));
}

async function run(owner) {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  const url = "ws://127.0.0.1:" + port;
  const cwd = await mkdtemp(join(tmpdir(), "voice-dictionary-"));
  let log = "";
  const children = [];
  const sockets = [];
  const env = { HOME: cwd, PATH: process.env.PATH, III_TELEMETRY_ENABLED: "false", NO_COLOR: "1" };
  function start(bin, ...args) {
    const child = spawn(bin, args, { cwd, env, stdio: ["ignore", "pipe", "inherit"] });
    children.push(child);
    return child;
  }
  try {
    await writeFile(join(cwd, "engine.yaml"),
      `workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: ${port}\n`);
    await writeFile(join(cwd, "voice.yaml"), "tts: {backend: router}\ndictionary: {worker: words}\n");
    start(engineBin, "--no-update-check", "--config", "engine.yaml").stdout.resume();
    const worker = await connect(url);
    sockets.push(worker);
    await register(worker, owner);
    let lists = 0;
    serve(worker, "dictionary::list", () => {
      lists++;
      return { entries: [{ word: "iii", languages: ["en"], say: { respell: "triple eye" } }] };
    });
    serve(worker, "router::speak", ({ text }) => ({
      provider: "test", model: "echo", audio_base64: Buffer.from(text).toString("base64"),
    }));
    const caller = await connect(url);
    sockets.push(caller);
    await register(caller, "reader");
    await until("dictionary registration", async () => {
      const info = await call(caller, "engine::workers::info", { name: owner, namespace: "default" });
      return info.functions.some((f) => f.function_id === "dictionary::list" && f.worker_name === owner);
    });

    const voice = start(voiceBin, "--url", url, "--config", "voice.yaml");
    voice.stdout.setEncoding("utf8").on("data", (chunk) => { log += chunk; });
    // A cold cache also leaves the text alone. Wait for the ownership
    // decision before checking the result in the wrong-owner case.
    if (owner !== "words") {
      await until("ownership refusal", () => log.includes("ownership unverified"));
    }
    const speak = (language) => call(caller, "voice::speak", {
      text: "iii", text_format: "plain", language,
    });
    await until("Voice pronunciation", async () => {
      let result;
      try {
        result = await speak("en-US");
      } catch (error) {
        if (error.message.includes("function_not_found")) return false;
        throw error;
      }
      assert.equal(result.backend, "router");
      const spoken = Buffer.from(result.audio_base64, "base64").toString();
      if (owner === "words") return spoken === "triple eye";
      assert.equal(spoken, "iii");
      return true;
    });
    if (owner === "words") {
      assert.ok(lists > 0);
      for (const language of ["de", undefined]) {
        const result = await speak(language);
        assert.equal(Buffer.from(result.audio_base64, "base64").toString(), "iii");
      }
    } else {
      assert.equal(lists, 0);
    }
    console.log("Verified dictionary owner:", owner);
  } catch (error) {
    console.error(log);
    throw error;
  } finally {
    for (const socket of sockets) socket.close();
    for (const child of children.reverse()) {
      if (child.exitCode !== null || child.signalCode !== null) continue;
      const done = once(child, "exit");
      child.kill("SIGKILL");
      await done;
    }
    await rm(cwd, { recursive: true, force: true });
  }
}

await run("words");
await run("other");
