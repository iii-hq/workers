// A model that does as it is told, for tests/real_agents.rs. "run: <command>"
// in the person's last message becomes a call of the shell tool, or of a
// sub-agent when the message says so. "write marker" asks the file tool.
import { createServer } from 'node:http'

const text = (content) => (typeof content === 'string' ? content : (content ?? []).map((part) => part.text ?? '').join('\n'))

let backgroundStep = 0

function reply({ messages, tools = [] }) {
  const at = messages.findLastIndex((message) => message.role === 'user')
  const said = text(messages[at]?.content)
  const saw = (marker) => messages.slice(0, at).some((m) => m.role === 'user' && text(m.content).includes(marker))
  if (said.includes('check the earlier marker') && saw('remember the server marker')) {
    return { role: 'assistant', content: 'Saw the server marker.' }
  }
  if (said.includes('check the return trip') && saw('check the earlier marker')) {
    return { role: 'assistant', content: 'Saw the ACP marker.' }
  }
  if (said.includes('remember the marker')) return { role: 'assistant', content: 'Marker saved.' }
  if (said.includes('which marker?')) {
    const remembered = messages.some((m) => m.role === 'assistant' && text(m.content) === 'Marker saved.')
    return { role: 'assistant', content: remembered ? 'Marker found.' : 'Forgot.' }
  }
  if (said.includes('hold the stream')) return { role: 'assistant', content: 'Still working.' }
  if (said.includes('change course')) return { role: 'assistant', content: 'Changed course.' }
  let command = [...said.matchAll(/run: ([^\n"<]+)/g)].at(-1)?.[1]?.trim()
  const done = messages.slice(at + 1).some((message) => message.role === 'tool')
  const names = tools.map((tool) => tool.function?.name)
  const filePath = said.match(/write marker: ([^\n"<]+made\.txt)/)?.[1]
  const settings = said.match(/write settings: ([^\n"<]+config\.yaml)/)?.[1]
  const writeTool = names.find((name) => ['write', 'developer__write', 'editor', 'write_file', 'Write'].includes(name))
  if ((filePath || settings) && !done && writeTool) {
    const fields = tools.find((tool) => tool.function?.name === writeTool).function.parameters?.properties ?? {}
    const path = settings ?? filePath
    const target = fields.path ? { path } : fields.file_path ? { file_path: path } : { filePath: path }
    const content = settings ? '# written' : 'written'
    const args = writeTool === 'editor' ? { path, new_text: content } : { ...target, content }
    const write = { name: writeTool, arguments: JSON.stringify(args) }
    return { role: 'assistant', tool_calls: [{ index: 0, id: `call_${Date.now()}`, type: 'function', function: write }] }
  }
  const shell = names.find((name) => ['bash', 'shell', 'developer__shell', 'Bash', 'run_shell_command', 'run_commands'].includes(name))
  // The first two calls launch a background command and finish the turn.
  // The next pair happens only if OpenCode continues on its own.
  if (shell && (said.includes('touch background-done') || saw('touch background-done'))) {
    switch (++backgroundStep) {
      case 1: break
      case 2: return { role: 'assistant', content: 'Running in the background.' }
      case 3: command = 'touch unexpected'; break
      default: return { role: 'assistant', content: 'Background report received.' }
    }
  } else if (!command || done) return { role: 'assistant', content: 'Done.' }
  const helper = names.find((name) => ['task', 'subagent'].includes(name))
  // fx's shell runs, reads and stops; before 0.0.17 it takes that in `request`.
  const takes = tools.find((tool) => tool.function?.name === shell)?.function?.parameters?.properties ?? {}
  const act = { action: 'run', command }
  let input = takes.request ? { request: act } : takes.action ? act : { command, description: 'As told' }
  if (shell === 'run_commands') input = { commands: [command] }
  if (shell === 'Bash' || shell === 'run_shell_command') input = { command }
  // A nested one has its sub-agent start another.
  const task = said.includes('nested sub-agent') ? `as a sub-agent, run: ${command}` : `run: ${command}`
  // Without such a tool it does nothing, so that the test sees it.
  const call = said.includes('sub-agent')
    ? [helper, { description: 'As told', prompt: task, subagent_type: 'general', agent: 'general' }]
    : [shell, { ...input, ...(command === 'sleep 4 && touch background-done' ? { background: true } : {}) }]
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
    if (request.url.startsWith('/v1/models?client_version=') && process.env.TOLD_GATEWAY_KEY &&
        request.headers.authorization === `Bearer ${process.env.TOLD_GATEWAY_KEY}`) {
      return response.end(JSON.stringify({ models: [
        { slug: 'm', visibility: 'list', context_window: 128000, max_tokens: 8192, input_modalities: ['text'] },
      ] }))
    }
    response.end(JSON.stringify({ object: 'list', data: [{ id: 'm', object: 'model' }] }))
  })
})
server.listen(Number(process.env.TOLD_MODEL_PORT), '127.0.0.1')
