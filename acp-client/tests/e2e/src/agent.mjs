// An ACP agent of a few lines. A message "RUN <command> THEN <command>" makes
// it ask for each command, and run the ones it is allowed. What it got as
// answers goes to the file in `ANSWERS`, one a line.
import { execSync } from 'node:child_process'
import { appendFileSync } from 'node:fs'
import { createInterface } from 'node:readline'

const send = (frame) => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...frame })}\n`)
const waiting = new Map()
let asked = 0
let cwd

function allowed(sessionId, command) {
  const id = `ask-${++asked}`
  const toolCall = { toolCallId: `call-${asked}`, title: command, kind: 'execute', status: 'pending', rawInput: { command } }
  const options = [
    { optionId: 'yes', name: 'Yes', kind: 'allow_once' },
    { optionId: 'no', name: 'No', kind: 'reject_once' },
  ]
  send({ id, method: 'session/request_permission', params: { sessionId, toolCall, options } })
  return new Promise((resolve) => waiting.set(id, (outcome) => resolve(outcome?.optionId === 'yes')))
}

async function prompt({ sessionId, prompt }) {
  const said = prompt.findLast((block) => block.type === 'text').text.trim()
  const commands = said.startsWith('RUN ') ? said.slice(4).split(' THEN ') : []
  for (const command of commands) {
    const yes = await allowed(sessionId, command)
    if (yes) execSync(command, { cwd })
    const ended = { sessionUpdate: 'tool_call_update', toolCallId: `call-${asked}`, status: yes ? 'completed' : 'failed' }
    send({ method: 'session/update', params: { sessionId, update: ended } })
    appendFileSync(process.env.ANSWERS, `${yes ? 'yes' : 'no'} ${command}\n`)
  }
  send({ method: 'session/update', params: { sessionId, update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'done' } } } })
  return { stopReason: 'end_turn' }
}

const answers = {
  initialize: () => ({ protocolVersion: 1, agentCapabilities: {}, authMethods: [] }),
  'session/new': (params) => {
    cwd = params.cwd
    return { sessionId: `made-up-${process.pid}` }
  },
  'session/prompt': prompt,
}

for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params, result } = JSON.parse(line)
  if (!method) {
    waiting.get(id)?.(result?.outcome)
    waiting.delete(id)
  } else if (id !== undefined) {
    const answer = answers[method]
    if (!answer) send({ id, error: { code: -32601, message: `no ${method}` } })
    // Not awaited: the answer to what a prompt asks comes on this loop.
    else Promise.resolve(answer(params)).then((result) => send({ id, result }))
  }
}
