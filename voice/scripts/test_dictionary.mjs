// Run the built Voice worker on a fresh engine. A local router echoes the
// text sent to synthesis and reports a misheard word for synthetic audio.
// Check both prompts, corrected transcripts and the final dictation event.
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

// One second of 16 kHz mono PCM. Stop closes the sentence.
function tone() {
  const pcm = Buffer.alloc(32000);
  for (let i = 0; i < 16000; i++) {
    pcm.writeInt16LE(Math.round(8000 * Math.sin(2 * Math.PI * 440 * i / 16000)), i * 2);
  }
  const header = Buffer.alloc(44);
  header.write("RIFF");
  header.writeUInt32LE(36 + pcm.length, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(16000, 24);
  header.writeUInt32LE(32000, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(pcm.length, 40);
  return { pcm, wav: Buffer.concat([header, pcm]) };
}

async function checkTranscripts(caller, prompts, events, trusted) {
  const { pcm, wav } = tone();
  const expected = trusted ? "iii" : "triple i";
  const hint = trusted ? "iii" : null;
  function checkText(result) {
    assert.equal(result.text, expected);
    assert.deepEqual(result.segments.map((s) => s.text), [expected]);
  }

  const file = await call(caller, "voice::transcribe", {
    audio_base64: wav.toString("base64"), language: "en",
  });
  assert.deepEqual(prompts, [hint]);
  assert.equal(file.text, expected);
  assert.deepEqual(file.segments.map((s) => s.text), trusted ? ["iii", ""] : ["triple", "i"]);
  assert.deepEqual(file.segments.map((s) => [s.start_secs, s.end_secs]), [[0, 0.5], [0.5, 1]]);

  const stopped = await dictate(caller, events, pcm, expected);
  assert.deepEqual(prompts, [hint, hint]);
  checkText(stopped);
}

async function dictate(caller, events, pcm, expected, afterStart = async () => {}) {
  const { session_id, live_words } = await call(caller, "voice::dictation::start", {
    output_function_id: "reader::transcript", language: "en",
  });
  assert.equal(live_words, false);
  await afterStart();
  for (let seq = 0; seq < 10; seq++) {
    const chunk = pcm.subarray(seq * 3200, (seq + 1) * 3200);
    await call(caller, "voice::dictation::push", {
      session_id, seq, pcm16_base64: chunk.toString("base64"),
    });
  }
  const stopped = await call(caller, "voice::dictation::stop", { session_id, cleanup: false });
  const finals = () => events.filter((e) => e.session_id === session_id && e.kind === "final");
  await until("dictation final", () => finals().length > 0);
  assert.deepEqual(finals().map((e) => e.text), [expected]);
  return stopped;
}

async function run(owner) {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  assert.ok(port !== 49134 && port !== 3113);
  const url = "ws://127.0.0.1:" + port;
  const cwd = await mkdtemp(join(tmpdir(), "voice-dictionary-"));
  let log = "";
  const children = [];
  const sockets = [];
  const env = { HOME: cwd, PATH: process.env.PATH, III_URL: url, III_ENGINE_WS_URL: url, III_TELEMETRY_ENABLED: "false", NO_COLOR: "1" };
  function start(bin, ...args) {
    const child = spawn(bin, args, { cwd, env, stdio: ["ignore", "pipe", "inherit"] });
    children.push(child);
    return child;
  }
  try {
    await writeFile(join(cwd, "engine.yaml"),
      `workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: ${port}\n`);
    await writeFile(join(cwd, "voice.yaml"), `tts: {backend: router}
stt: {backend: router, live_words: false, cleanup: {enabled: false}}
dictionary: {worker: words}
`);
    start(engineBin, "--no-update-check", "--config", "engine.yaml").stdout.resume();
    const worker = await connect(url);
    sockets.push(worker);
    await register(worker, owner);
    let lists = 0;
    let reloaded = false;
    serve(worker, "dictionary::list", () => {
      lists++;
      const respell = reloaded ? "new reading" : "triple eye";
      const entries = [{ word: "iii", replaces: ["triple i"], languages: ["en"], say: { respell } }];
      if (reloaded) entries.push({ word: "future" });
      return { entries };
    });
    serve(worker, "router::speak", ({ text }) => ({
      provider: "test", model: "echo", audio_base64: Buffer.from(text).toString("base64"),
    }));
    let locality = "local";
    serve(worker, "router::provider::list", () => ({ providers: [{ id: "sherpa", locality }] }));
    let namesAsked = 0;
    serve(worker, "harness::projects::list", ({ version }) => {
      namesAsked++;
      assert.equal(version, 2);
      return { version: 2, revision: 1, projects: [{ id: "prj_1", name: "Acme Web" }] };
    });
    serve(worker, "directory::skills::list", (asked) => {
      namesAsked++;
      // The phrases come only with the whole rows.
      assert.notEqual(asked?.include_description, false);
      return { skills: [{ id: "ship", title: "Ship", phrases: ["ship it"] }, { id: "voice", title: "Voice" }] };
    });
    const prompts = [];
    const terms = [];
    const models = [];
    const providers = [];
    serve(worker, "router::transcribe", ({ prompt, model, provider, terms: words }) => {
      terms.push(words ?? null);
      providers.push(provider);
      models.push(model ?? null);
      prompts.push(prompt ?? null);
      return {
        provider: "sherpa", model: "listener", text: "triple i",
        segments: [
          { text: "triple", start_secs: 0, end_secs: 0.5 },
          { text: "i", start_secs: 0.5, end_secs: 1 },
        ],
      };
    });
    const caller = await connect(url);
    sockets.push(caller);
    await register(caller, "reader");
    const events = [];
    serve(caller, "reader::transcript", (event) => {
      events.push(event);
      return {};
    });
    await until("dictionary registration", async () => {
      const info = await call(caller, "engine::workers::info", { name: owner, namespace: "default" });
      return info.functions.some((f) => f.function_id === "dictionary::list" && f.worker_name === owner);
    });

    const voice = start(voiceBin, "--url", url, "--config", "voice.yaml");
    voice.stdout.setEncoding("utf8").on("data", (chunk) => { log += chunk; });
    // A cold cache also leaves the text alone. Wait for the ownership
    // decision before checking the result in the wrong-owner case.
    if (owner !== "words") {
      await until("ownership refusal", () => log.includes("in Voice's namespace") && log.includes("words"));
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
    await checkTranscripts(caller, prompts, events, owner === "words");
    if (owner === "words") {
      assert.ok(lists > 0);
      for (const language of ["de", undefined]) {
        const result = await speak(language);
        assert.equal(Buffer.from(result.audio_base64, "base64").toString(), "iii");
      }
      // Move to another recognizer with new vocabulary while a
      // dictation still holds the old destination.
      const { pcm, wav } = tone();
      const old = await dictate(caller, events, pcm, "triple i", async () => {
        const { value } = await call(caller, "configuration::get", { id: "voice", raw: true });
        value.stt.router = { model: "sherpa::next" };
        reloaded = true;
        await call(caller, "configuration::set", { id: "voice", value });
        await until("replacement vocabulary", async () => {
          const result = await speak("en-US");
          return Buffer.from(result.audio_base64, "base64").toString() === "new reading";
        });
      });
      assert.equal(old.text, "triple i");
      assert.equal(models.at(-1), null);
      assert.equal(prompts.at(-1), null);
      const recording = { audio_base64: wav.toString("base64"), language: "en" };
      const before = prompts.length;
      await assert.rejects(call(caller, "voice::transcribe", {
        ...recording, agreed: [],
      }), /not_agreed/);
      assert.equal(prompts.length, before);
      const next = await call(caller, "voice::transcribe", {
        ...recording, agreed: ["sherpa"],
      });
      assert.equal(providers.at(-1), "sherpa");
      assert.equal(models.at(-1), "sherpa::next");
      assert.ok(prompts.at(-1).split(", ").includes("future"));
      assert.equal(next.text, "iii");

      // Names go only while the setting is on, and nobody is asked for them before.
      assert.equal(namesAsked, 0);
      assert.ok(terms.every((words) => words === null));
      for (const [on, expected] of [[true, ["Acme Web", "iii", "future", "ship it"]], [false, null]]) {
        const { value } = await call(caller, "configuration::get", { id: "voice", raw: true });
        value.stt.listen_for_names = on;
        await call(caller, "configuration::set", { id: "voice", value });
        await until("names " + (on ? "sent" : "kept"), async () => {
          await call(caller, "voice::transcribe", { ...recording, agreed: ["sherpa"] });
          return JSON.stringify(terms.at(-1)) === JSON.stringify(expected);
        });
        if (on) {
          const prompt = prompts.at(-1);
          locality = "remote";
          await call(caller, "voice::transcribe", { ...recording, agreed: ["sherpa"] });
          assert.deepEqual(terms.at(-1), ["iii", "future"]);
          assert.equal(prompts.at(-1), prompt);
        }
      }
    } else {
      assert.equal(lists, 0);
      assert.equal(namesAsked, 0);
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
