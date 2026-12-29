// A model that does as it is told, for tests/real_agents.rs. "run: <command>"
// in the person's last message becomes a call of the shell tool, or of a
// sub-agent when the message says so. Anything else gets "Done.".
import { createServer } from 'node:http'

const text = (content) => (typeof content === 'string' ? content : (content ?? []).map((part) => part.text ?? '').join('\n'))

function reply({ messages, tools = [] }) {
  const at = messages.findLastIndex((message) => message.role === 'user')
  const said = text(messages[at]?.content)
  if (said.includes('remember the marker')) return { role: 'assistant', content: 'Marker saved.' }
  if (said.includes('which marker?')) {
    const remembered = messages.some((m) => m.role === 'assistant' && text(m.content) === 'Marker saved.')
    return { role: 'assistant', content: remembered ? 'Marker found.' : 'Forgot.' }
  }
  if (said.includes('hold the stream')) return { role: 'assistant', content: 'Still working.' }
  if (said.includes('change course')) return { role: 'assistant', content: 'Changed course.' }
  const command = [...said.matchAll(/run: ([^\n"<]+)/g)].at(-1)?.[1]?.trim()
  const done = messages.slice(at + 1).some((message) => message.role === 'tool')
  if (!command || done) return { role: 'assistant', content: 'Done.' }
  const names = tools.map((tool) => tool.function?.name)
  const shell = names.find((name) => ['bash', 'shell'].includes(name))
  const helper = names.find((name) => ['task', 'subagent'].includes(name))
  // Without such a tool it does nothing, so that the test sees it.
  const call = said.includes('sub-agent')
    ? [helper, { description: 'As told', prompt: `run: ${command}`, subagent_type: 'general', agent: 'general' }]
    : [shell, { command, description: 'As told' }]
  if (!call[0]) return { role: 'assistant', content: 'Done.' }
  const run = { name: call[0], arguments: JSON.stringify(call[1]) }
  return { role: 'assistant', tool_calls: [{ index: 0, id: `call_${Date.now()}`, type: 'function', function: run }] }
}

const usage = { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 }

function answer(response, asked) {
  const message = reply(asked)
  const finish_reason = message.tool_calls ? 'tool_calls' : 'stop'
  const base = { id: 'told', created: 1, model: 'm' }
  if (!asked.stream) {
    response.writeHead(200, { 'content-type': 'application/json' })
    const choices = [{ index: 0, message, finish_reason }]
    return response.end(JSON.stringify({ ...base, object: 'chat.completion', choices, usage }))
  }
  const chunk = (choices, more) => `data: ${JSON.stringify({ ...base, object: 'chat.completion.chunk', choices, ...more })}\n\n`
  response.writeHead(200, { 'content-type': 'text/event-stream' })
  response.write(chunk([{ index: 0, delta: message, finish_reason: null }]))
  const finish = () => {
    response.write(chunk([{ index: 0, delta: {}, finish_reason }]))
    response.end(`${chunk([], { usage })}data: [DONE]\n\n`)
  }
  // Leave time for a steer or Stop after the first words reach the chat.
  if (message.content !== 'Still working.') return finish()
  const timer = setTimeout(finish, 4000)
  response.once('close', () => clearTimeout(timer))
}

const server = createServer((request, response) => {
  let body = ''
  request.on('data', (data) => (body += data))
  request.on('end', () => {
    if (request.method === 'POST') return answer(response, JSON.parse(body))
    response.end(JSON.stringify({ object: 'list', data: [{ id: 'm', object: 'model' }] }))
  })
})
server.listen(Number(process.env.TOLD_MODEL_PORT), '127.0.0.1')
