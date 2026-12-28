// A made-up Anthropic API. A message "RUN <command> THEN <command>" makes the
// model call Bash with one after the other, whatever each comes to; any other
// message gets a line of text. `requests` keeps what it was sent.
import { createServer } from 'node:http'

const blocks = (message) => (typeof message.content === 'string' ? [{ type: 'text', text: message.content }] : message.content)
const isResult = (message) => blocks(message).some((block) => block.type === 'tool_result')

/** What the model does with `body`: `{ command }` or `{ text }`. */
function decide({ messages = [], tools = [] }) {
  const asked = messages.findLastIndex((message) => message.role === 'user' && !isResult(message))
  const words = asked < 0 ? [] : blocks(messages[asked]).filter((block) => block.type === 'text' && !block.text.includes('<system-reminder>'))
  const said = words.at(-1)?.text.trim() ?? ''
  // Claude Code also asks for titles and the like, with no tools.
  const works = said.startsWith('RUN ') && tools.some((tool) => tool.name === 'Bash')
  const done = messages.slice(asked + 1).filter(isResult).length
  const command = works ? said.slice(4).split(' THEN ')[done] : undefined
  return command ? { command } : { text: `heard: ${said.slice(0, 60)}` }
}

function* events(body, id) {
  const done = decide(body)
  const usage = { input_tokens: 100, output_tokens: 1 }
  const message = { id: `msg_${id}`, type: 'message', role: 'assistant', model: body.model, content: [], stop_reason: null, stop_sequence: null, usage }
  yield { type: 'message_start', message }
  if (done.command) {
    yield { type: 'content_block_start', index: 0, content_block: { type: 'tool_use', id: `toolu_${id}`, name: 'Bash', input: {} } }
    const input = JSON.stringify({ command: done.command, description: 'made up' })
    yield { type: 'content_block_delta', index: 0, delta: { type: 'input_json_delta', partial_json: input } }
  } else {
    yield { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }
    yield { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: done.text } }
  }
  yield { type: 'content_block_stop', index: 0 }
  yield { type: 'message_delta', delta: { stop_reason: done.command ? 'tool_use' : 'end_turn', stop_sequence: null }, usage: { output_tokens: 5 } }
  yield { type: 'message_stop' }
}

export async function startApi() {
  const requests = []
  const server = createServer(async (request, response) => {
    let raw = ''
    for await (const chunk of request) raw += chunk
    const json = (value) => response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(value))
    if (request.method !== 'POST') return json({ data: [] })
    if (request.url.includes('count_tokens')) return json({ input_tokens: 10 })
    if (!request.url.startsWith('/v1/messages')) return json({})
    requests.push(raw)
    response.writeHead(200, { 'content-type': 'text/event-stream' })
    for (const event of events(JSON.parse(raw), requests.length)) {
      response.write(`event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`)
    }
    response.end()
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  return { requests, port: server.address().port, close: () => server.close() }
}
