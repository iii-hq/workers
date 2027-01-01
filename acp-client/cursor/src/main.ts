import { randomUUID } from 'node:crypto'
import { Readable } from 'node:stream'
import { agent, methods, ndJsonStream, type RequestError } from '@agentclientprotocol/sdk'
import { Adapter } from './adapter.ts'
import { failed, fromCursor } from './errors.ts'
import { MAX_LINE_BYTES } from './message.ts'
import { claimOutput } from './output.ts'

const output = claimOutput()
const input = Readable.toWeb(process.stdin) as ReadableStream<Uint8Array>

const adapter: Adapter = new Adapter(
  (update) => connection.client.notify(methods.client.session.update, update),
  async (url, message, requestId) => {
    const link = { mode: 'url' as const, requestId, elicitationId: randomUUID(), url, message }
    const answer = await connection.client.request<{ action: string }>(methods.client.elicitation.create, link)
    return answer.action === 'accept'
  },
)

const connection = agent({ name: 'grok-build-cursor' })
  .onRequest(methods.agent.initialize, ({ params }) => adapter.initialize(params))
  .onRequest(methods.agent.authenticate, ({ params, requestId }) => adapter.authenticate(params, requestId))
  .onRequest(methods.agent.session.new, ({ params }) => adapter.open(params))
  .onRequest(methods.agent.session.resume, async ({ params }) => {
    const { configOptions } = await adapter.open(params, params.sessionId)
    return { configOptions }
  })
  .onRequest(methods.agent.session.setConfigOption, ({ params }) => adapter.setOption(params))
  .onRequest(methods.agent.session.prompt, ({ params }) => adapter.prompt(params))
  .onRequest(methods.agent.session.close, async ({ params }) => {
    await adapter.close(params.sessionId)
    return {}
  })
  .onNotification(methods.agent.session.cancel, ({ params }) => adapter.cancel(params.sessionId))
  .connect(ndJsonStream(output, input, { maxMessageBytes: MAX_LINE_BYTES }))

let ending = false
async function end(code: number, reason?: RequestError): Promise<void> {
  if (ending) return
  ending = true
  await adapter.closeAll(reason)
  process.exit(code)
}

connection.closed.then(() => end(0))
process.on('SIGTERM', () => end(0))
process.on('SIGINT', () => end(0))
// Without the error's other fields, which may hold a request.
const log = (error: unknown) => console.error(error instanceof Error ? error.stack : String(error))
process.on('uncaughtException', (error) => {
  log(error)
  void end(1, failed(`The Cursor SDK crashed: ${fromCursor(error).message}`))
})
// A promise of the SDK nobody waits for, as after a stop: the run itself says how it ends.
process.on('unhandledRejection', log)
