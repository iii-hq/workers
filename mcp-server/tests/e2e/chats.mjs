// The four chat tools on a running engine, asked as an MCP client asks.
// usage: node chats.mjs http://127.0.0.1:PORT/mcp FOLDER
import assert from 'node:assert/strict'

const [url, folder] = process.argv.slice(2)
let session
let id = 0

async function rpc(method, params) {
  const headers = { 'content-type': 'application/json', accept: 'application/json, text/event-stream' }
  if (session) headers['mcp-session-id'] = session
  const note = method.startsWith('notifications/')
  const body = JSON.stringify({ jsonrpc: '2.0', ...(note ? {} : { id: ++id }), method, params })
  const response = await fetch(url, { method: 'POST', headers, body })
  session = response.headers.get('mcp-session-id') ?? session
  const text = await response.text()
  if (note) return
  const data = text.split('\n').find((line) => line.startsWith('data:'))
  return JSON.parse(data ? data.slice(5) : text)
}

async function ask(name, args) {
  const { result, error } = await rpc('tools/call', { name, arguments: args })
  assert(result, JSON.stringify(error))
  return { failed: result.isError === true, text: result.content.map((part) => part.text).join('\n') }
}

async function tool(name, args) {
  const { failed, text } = await ask(name, args)
  assert(!failed, `${name}: ${text}`)
  return JSON.parse(text)
}

const call = async (function_id, payload) => (await tool('iii_call', { function_id, payload })).result

async function timed(work) {
  const from = Date.now()
  return [await work, Date.now() - from]
}

const model = { model: 'gpt-6.3-astra', provider: 'openai' }
const send = async (message, more = {}) => (await call('harness::send', { message, ...model, ...more })).session_id

async function check(name, work) {
  await work()
  console.log(`ok  ${name}`)
}

await rpc('initialize', {
  protocolVersion: '2025-06-18',
  capabilities: {},
  clientInfo: { name: 'mcp-server-e2e', version: '0' },
})
await rpc('notifications/initialized', {})

let project
let slow
let held

await check('the four tools are offered, and the project is listed', async () => {
  const offered = (await rpc('tools/list', {})).result.tools.map((t) => t.name)
  for (const name of ['iii_project_list', 'iii_chat_list', 'iii_chat_read', 'iii_chat_wait']) {
    assert(offered.includes(name), name)
  }
  const made = await call('harness::projects::create', { name: 'Garden', color: 'green', folders: [folder] })
  project = { metadata: { project_id: made.project.id } }
  assert.deepEqual(await tool('iii_project_list', {}), {
    projects: [{ project_id: made.project.id, name: 'Garden', folders: ['garden'] }],
  })
})

await Promise.all([
  check('a wait ends with its time, and with the turn', async () => {
    slow = await send('Write a slow story about the pear tree', { session: project })
    const [first, ms] = await timed(tool('iii_chat_wait', { chat_id: slow, wait_ms: 2000 }))
    assert.equal(first.state, 'still_working')
    assert(ms >= 1900 && ms < 6000, `${ms} ms`)
    let end
    let took
    for (let i = 0; i < 4 && end?.state !== 'done'; i++) {
      ;[end, took] = await timed(tool('iii_chat_wait', { chat_id: slow, wait_ms: 25000 }))
    }
    assert.equal(end.state, 'done')
    assert.match(end.reply, /made-up model/)
    assert(!('note' in end), end.note)
    assert(took < 24000, `its time limit ended the wait, not the turn (${took} ms)`)
  }),
  check('a held call wakes the wait, and is named without its arguments', async () => {
    held = await send('run it', { session: project, options: { functions: { allow: ['*'] } } })
    const [needs, ms] = await timed(tool('iii_chat_wait', { chat_id: held, wait_ms: 25000 }))
    assert.equal(needs.state, 'needs_person')
    assert.deepEqual(needs.waiting_for, [{ kind: 'approval', summary: 'Call shell::exec' }])
    assert(!('note' in needs), needs.note)
    assert(ms < 20000, `${ms} ms`)
    const { messages } = await tool('iii_chat_read', { chat_id: held })
    const calls = messages.flatMap((m) => m.calls ?? [])
    assert(calls.some((c) => c.function === 'shell::exec' && !('worked' in c)))
    assert(!JSON.stringify(calls).includes('"command"'))
    await call('harness::stop', { session_id: held })
    assert.equal((await tool('iii_chat_wait', { chat_id: held, wait_ms: 15000 })).state, 'stopped')
  }),
  check('a long message is read in parts', async () => {
    const long = await send('a long text')
    let end
    for (let i = 0; i < 4 && end?.state !== 'done'; i++) end = await tool('iii_chat_wait', { chat_id: long })
    const read = (more) => tool('iii_chat_read', { chat_id: long, ...more })
    const part = (await read({ max_chars: 1000 })).messages.at(-1)
    let { text, next_text_offset: at } = part
    assert(at, 'the first part is not all')
    while (at) {
      const [next] = (await read({ entry_id: part.entry_id, text_offset: at, max_chars: 5000 })).messages
      text += next.text
      at = next.next_text_offset
    }
    assert.equal(text, end.reply)
  }),
])

await check("the project's chats are listed, and a list goes on page by page", async () => {
  const { chats } = await tool('iii_chat_list', { project_id: project.metadata.project_id })
  assert.deepEqual(new Set(chats.map((c) => c.chat_id)), new Set([slow, held]))
  assert(chats.every((c) => !('metadata' in c)))
  const first = await tool('iii_chat_list', { limit: 1 })
  const second = await tool('iii_chat_list', { limit: 1, cursor: first.next_cursor })
  assert.notEqual(first.chats[0].chat_id, second.chats[0].chat_id)
})

await check('an unknown chat is an error', async () => {
  const { failed, text } = await ask('iii_chat_read', { chat_id: 's_nobody' })
  assert(failed)
  assert.equal(text, 'no chat has the id `s_nobody`')
})

await check('the waits leave no observer behind', async () => {
  let left
  for (let i = 0; i < 20; i++) {
    left = JSON.stringify(await call('engine::observers::list', {})).includes('mcp-server::observed')
    if (!left) return
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  assert(!left)
})
