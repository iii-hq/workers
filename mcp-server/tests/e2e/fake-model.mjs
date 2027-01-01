// A made-up OpenAI server on loopback: the same answer every time.
// The person's message picks it: "slow" streams for 20 s, "long" writes 60
// paragraphs, "run it" calls `shell::exec`.
import { createServer } from 'node:http'

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const textOf = (content) =>
  typeof content === 'string' ? content : (content ?? []).map((part) => part.text ?? '').join(' ')

function reply(ask) {
  if (/\blong\b/.test(ask)) {
    const line = 'The garden has a red gate, a stone path and an old pear tree that somebody planted a long time ago.'
    return Array.from({ length: 60 }, (_, i) => `**Part ${i + 1}.** ${line}`).join('\n\n')
  }
  return `This is the made-up model. You wrote: "${ask.slice(0, 200)}"`
}

createServer(async (req, res) => {
  const json = (status, body) => {
    res.writeHead(status, { 'content-type': 'application/json' })
    res.end(JSON.stringify(body))
  }
  if (req.method === 'GET' && req.url.endsWith('/models')) {
    return json(200, { object: 'list', data: [{ id: 'gpt-6.3-astra', object: 'model' }] })
  }
  if (!req.url.endsWith('/chat/completions')) return json(404, { error: { message: 'not in the made-up model' } })
  let raw = ''
  for await (const part of req) raw += part
  const body = JSON.parse(raw)
  const said = body.messages.filter((m) => m.role === 'user').map((m) => textOf(m.content))
  // The harness asks for a title in a call of its own, and adds blocks in tags.
  const naming = said.at(-1)?.startsWith('First message:')
  const ask = said.findLast((text) => !/^<\w+>/.test(text.trim())) ?? ''
  const answered = body.messages.some((m) => m.role === 'tool')
  const text = naming ? JSON.stringify({ title: 'A made-up chat', description: 'About a garden' }) : reply(ask)
  const usage = { prompt_tokens: 1200, completion_tokens: 100, total_tokens: 1300 }
  const base = { id: 'chatcmpl-made-up', created: Math.floor(Date.now() / 1000), model: body.model }
  if (!body.stream) {
    const choices = [{ index: 0, message: { role: 'assistant', content: text }, finish_reason: 'stop' }]
    return json(200, { ...base, object: 'chat.completion', choices, usage })
  }
  res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' })
  const send = (choices, extra = {}) =>
    res.write(`data: ${JSON.stringify({ ...base, object: 'chat.completion.chunk', choices, ...extra })}\n\n`)
  const end = (finish_reason) => {
    send([{ index: 0, delta: {}, finish_reason }])
    send([], { usage })
    res.end('data: [DONE]\n\n')
  }
  if (!naming && !answered && body.tools?.length && /\brun it\b/.test(ask)) {
    const call = { function: 'shell::exec', description: 'Look at the clock', payload: { command: 'date' } }
    const named = { name: body.tools[0].function.name, arguments: JSON.stringify(call) }
    send([{ index: 0, delta: { tool_calls: [{ index: 0, id: 'call_1', type: 'function', function: named }] }, finish_reason: null }])
    return end('tool_calls')
  }
  const words = text.match(/\S+\s*/g)
  const pause = !naming && /\bslow\b/.test(ask) ? 20000 / words.length : 5
  for (const word of words) {
    if (res.destroyed) return
    send([{ index: 0, delta: { content: word }, finish_reason: null }])
    await sleep(pause)
  }
  end('stop')
}).listen(Number(process.argv[2]), '127.0.0.1')
