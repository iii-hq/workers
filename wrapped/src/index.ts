import { registerWorker } from 'iii-sdk'
import { REQUEST, RESPONSE } from './schema.ts'
import { createWrapped, type Request } from './wrapped.ts'

const url = process.env.III_URL ?? process.env.III_ENGINE_URL
if (!url) throw new Error('III_URL is not set')

const iii = registerWorker(url, {
  workerName: 'wrapped',
  workerDescription: 'A look back at the year a person spent with their agents.',
})

const wrapped = createWrapped((function_id, payload) => iii.call({ function_id, payload, timeoutMs: 30_000 }))

iii.registerFunction('wrapped::report', (input: Request) => wrapped(input), {
  description:
    'Count one year of chats: prompts per day and hour, models, agents at work, handoffs and cost. Reads times, models and costs, never what was said.',
  metadata: { internal: true, title: 'Count a year of chats' },
  request_format: REQUEST,
  response_format: RESPONSE,
})

console.log('wrapped worker connected')

const shutdown = async () => {
  await iii.shutdown()
  process.exit(0)
}
process.on('SIGINT', shutdown)
process.on('SIGTERM', shutdown)
