#!/usr/bin/env node
// Test double for `agy`: `--version` prints one, `models` lists three models, `usage --json` prints
// agy-usage.json (a real agy 1.5.22 answer), `acp` is an ACP agent over stdio. A prompt picks its
// behaviour from a `SCENARIO:<name>` marker; the default echoes how it was launched (args, hook,
// env, session params), so tests can assert them.
import { closeSync, existsSync, readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

const args = process.argv.slice(2);
if (args[0] === '--version') {
  process.stdout.write('9.9.9\n');
  process.exit(0);
}
if (args[0] === 'models') {
  process.stdout.write(
    'Fetching available models...\nfake-pro-low\tFake Pro (Low)\nfake-pro-high\tFake Pro (High)\nfake-flash\tFake Flash\n',
  );
  process.exit(0);
}
if (args[0] === 'usage') {
  // FAKE_AGY_USAGE, set by a test's wrapper script (agy's env is an allowlist): `exhausted` spends
  // the Gemini five-hour limit until an hour from now.
  const answer = JSON.parse(readFileSync(new URL('agy-usage.json', import.meta.url), 'utf8'));
  if (process.env.FAKE_AGY_USAGE === 'exhausted') {
    const bucket = answer.command.data.groups[0].buckets.find((b) => b.id === 'gemini-5h');
    Object.assign(bucket, { remaining_fraction: 0, reset_time: new Date(Date.now() + 3_600_000).toISOString() });
  }
  process.stdout.write(JSON.stringify(answer));
  process.exit(0);
}

export const SESSION_ID = '11111111-2222-4333-8444-555555555555';
const send = (message) => process.stdout.write(`${JSON.stringify(message)}\n`);
const update = (sessionUpdate, fields) =>
  send({ jsonrpc: '2.0', method: 'session/update', params: { sessionId: SESSION_ID, update: { sessionUpdate, ...fields } } });
const chunk = (sessionUpdate, text) => update(sessionUpdate, { content: { type: 'text', text } });
const usage = { inputTokens: 100, outputTokens: 20, cachedReadTokens: 50, cachedWriteTokens: 0, thoughtTokens: 5 };
const blockedCall = (toolCallId, name, rawInput) => {
  update('tool_call', { toolCallId, name, title: `Run ${name}`, status: 'in_progress', rawInput });
  update('tool_call_update', { toolCallId, name, status: 'failed', rawInput, rawOutput: 'tool call denied by pre-tool hook' });
};

let session = null;
let modelId = null;
let prompt = null; // { id, onCancel }
let extraBlocks = []; // prompt blocks after the conversation text (images and their markers)
const waiting = new Map(); // our request id -> resolve

createInterface({ input: process.stdin }).on('line', (line) => {
  const message = JSON.parse(line);
  if (message.method === undefined) return waiting.get(message.id)?.(message);
  const reply = (result) => send({ jsonrpc: '2.0', id: message.id, result });
  switch (message.method) {
    case 'initialize':
      return reply({ protocolVersion: 1, agentCapabilities: {} });
    case 'session/new':
      session = message.params;
      return reply({ sessionId: SESSION_ID });
    case 'session/set_model':
      modelId = message.params.modelId;
      return reply({});
    case 'session/cancel':
      return prompt?.onCancel();
    case 'session/prompt':
      extraBlocks = message.params.prompt.slice(1);
      return runPrompt(message.id, message.params.prompt[0].text);
  }
});
process.stdin.on('end', () => process.exit(0));

function finish(id, stopReason) {
  prompt = null;
  send({ jsonrpc: '2.0', id, result: { stopReason, usage } });
}

async function runPrompt(id, text) {
  const scenario = /SCENARIO:(\w+)/.exec(text)?.[1] ?? 'echo';
  prompt = { id, onCancel: () => finish(id, 'cancelled') };
  if (scenario === 'quota') {
    prompt = null;
    return send({ jsonrpc: '2.0', id, error: { code: -32603, message: 'Individual quota reached. Please upgrade your subscription.' } });
  }
  if (scenario === 'crash') {
    process.stderr.write('panic: something broke\n');
    process.exit(1);
  }
  if (scenario === 'hang') return chunk('agent_message_chunk', 'thinking...');
  if (scenario === 'stubborn') {
    // Outlives the client's kill for its whole grace period: ignores SIGTERM and the end of stdin.
    process.on('SIGTERM', () => {});
    process.stdin.removeAllListeners('end');
    setInterval(() => {}, 1_000);
    return chunk('agent_message_chunk', 'thinking...');
  }
  if (scenario === 'thought') {
    chunk('agent_thought_chunk', 'Weighing it.');
    chunk('agent_message_chunk', 'Done.');
    return finish(id, 'end_turn');
  }
  if (scenario === 'maxtokens') {
    chunk('agent_message_chunk', 'cut sho');
    return finish(id, 'max_tokens');
  }
  if (scenario === 'call') {
    chunk('agent_message_chunk', 'Vou listar.');
    blockedCall('t1', 'mcp_iii_agent_call', { function: 'engine::workers::list', payload: {}, toolSummary: 'List workers' });
    blockedCall('t2', 'mcp_iii_engine__workers__list', { toolSummary: 'List workers' });
    // Without a cancel, the model would answer the block in a second step.
    setTimeout(() => {
      if (prompt?.id !== id) return;
      chunk('agent_message_chunk', 'Both calls were blocked.');
      finish(id, 'end_turn');
    }, 2_000);
    return;
  }
  if (scenario === 'clashcall') {
    // One call to each of two functions whose ids encode alike.
    blockedCall('t1', 'mcp_iii_engine__workers__list', {});
    blockedCall('t2', 'mcp_iii_engine__workers__list_2', {});
    return;
  }
  if (scenario === 'chattycall') {
    // agy keeps reporting on a call it already made: that must not hold the batch open.
    blockedCall('t1', 'mcp_iii_agent_call', { function: 'engine::workers::list', payload: {} });
    const ticker = setInterval(() => update('tool_call_update', { toolCallId: 't1', status: 'failed' }), 100);
    prompt.onCancel = () => {
      clearInterval(ticker);
      finish(id, 'cancelled');
    };
    setTimeout(() => {
      clearInterval(ticker);
      if (prompt?.id === id) finish(id, 'end_turn');
    }, 3_000);
    return;
  }
  if (scenario === 'mutecall') {
    // On session/cancel agy closes its stdout and keeps running.
    prompt.onCancel = () => closeSync(1);
    blockedCall('t1', 'mcp_iii_agent_call', { function: 'engine::workers::list', payload: {} });
    return;
  }
  if (scenario === 'splitcall') {
    // ACP lets an update leave out what did not change: the name comes first, the input after it.
    update('tool_call', { toolCallId: 't1', name: 'mcp_iii_agent_call', title: 'Run mcp_iii_agent_call', status: 'pending' });
    update('tool_call_update', { toolCallId: 't1', status: 'failed', rawInput: { function: 'engine::workers::list', payload: {} } });
    // A client that missed the call never cancels: end the turn so its test fails instead of hanging.
    setTimeout(() => prompt?.id === id && finish(id, 'end_turn'), 2_000);
    return;
  }
  if (scenario === 'deafcall') {
    // Never answers the prompt after session/cancel.
    prompt.onCancel = () => {};
    blockedCall('t1', 'mcp_iii_agent_call', { function: 'engine::workers::list', payload: {} });
    return;
  }
  if (scenario === 'callthenerror') {
    // The step after the calls fails fast (a 429), before the client's cancel goes out.
    blockedCall('t1', 'mcp_iii_agent_call', { function: 'engine::workers::list', payload: {} });
    setTimeout(() => {
      prompt = null;
      send({ jsonrpc: '2.0', id, error: { code: -32603, message: 'RESOURCE_EXHAUSTED (code 429): per-minute limit' } });
    }, 50);
    return;
  }
  if (scenario === 'builtin') {
    chunk('agent_message_chunk', 'Let me check.');
    blockedCall('t1', 'run_command', { CommandLine: 'ls' });
    // A tool the hook let through asks for permission: the client must refuse it.
    const answer = await new Promise((resolve) => {
      waiting.set('p1', resolve);
      send({
        jsonrpc: '2.0',
        id: 'p1',
        method: 'session/request_permission',
        params: {
          sessionId: SESSION_ID,
          toolCall: { toolCallId: 't2', name: 'write_to_file', rawInput: { path: 'x' } },
          options: [
            { optionId: 'allow', name: 'Allow', kind: 'allow_once' },
            { optionId: 'deny', name: 'Deny', kind: 'reject_once' },
          ],
        },
      });
    });
    chunk('agent_message_chunk', `permission:${answer.result.outcome.optionId}`);
    return finish(id, 'end_turn');
  }
  const toolsFile = session.mcpServers[0]?.args?.at(-1);
  const report = JSON.stringify({
    args,
    cwd: process.cwd(),
    hooks: existsSync('.agents/hooks.json'),
    iiiEnv: Object.keys(process.env).filter((key) => key.startsWith('III_')),
    proxy: process.env.HTTPS_PROXY ?? null,
    meta: session._meta ?? null,
    modelId,
    mcpServers: session.mcpServers.map((server) => server.name),
    tools: toolsFile ? JSON.parse(readFileSync(toolsFile, 'utf8')) : null,
    prompt: text,
    extraBlocks,
  });
  chunk('agent_message_chunk', report.slice(0, 10));
  chunk('agent_message_chunk', report.slice(10));
  finish(id, 'end_turn');
}
