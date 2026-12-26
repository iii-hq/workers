import { existsSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { registerWorker } from 'iii-sdk'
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
  request_format: {
    type: 'object',
    properties: {
      year: { type: 'integer', description: 'Defaults to this year, and in January to the year that ended.' },
      time_zone: { type: 'string', description: 'The person’s IANA time zone. Defaults to UTC.' },
    },
  },
  response_format: {
    type: 'object',
    properties: {
      report: {
        type: 'object',
        description: 'The numbers. A part is missing when there is too little for it.',
        properties: {
          year: { type: 'integer' },
          since: { type: ['string', 'null'], description: 'The first day with a prompt.' },
          prompts: { type: 'integer' },
          peakAgents: { type: 'integer', description: 'Most agents working at the same moment.' },
          title: { type: 'string' },
        },
        required: ['year', 'since', 'prompts', 'peakAgents', 'title'],
      },
      titles: { type: 'object', additionalProperties: { type: 'string' } },
      unread_chats: { type: 'integer' },
    },
    required: ['report', 'titles', 'unread_chats'],
  },
})

const ASSETS: Readonly<Record<string, { file: string; kind: string; contentType: string }>> = {
  'wrapped/page.js': { file: 'page.js', kind: 'script', contentType: 'text/javascript' },
  'wrapped/styles.css': { file: 'styles.css', kind: 'style', contentType: 'text/css' },
}

/** The page lies beside the published bundle, and in `ui/dist` in a source checkout. */
const here = dirname(fileURLToPath(import.meta.url))
const uiDir = existsSync(join(here, 'page.js')) ? here : join(here, '..', 'ui', 'dist')

iii.registerFunction(
  'wrapped::ui-content',
  async ({ path }: { path: string }) => {
    const asset = Object.hasOwn(ASSETS, path) ? ASSETS[path] : undefined
    if (!asset) throw new Error(`unknown ui asset: ${path}`)
    return { content: await readFile(join(uiDir, asset.file), 'utf8'), content_type: asset.contentType }
  },
  {
    description: 'Serve the Wrapped page.',
    metadata: { internal: true, title: 'Serve the Wrapped page' },
    request_format: { type: 'object', properties: { path: { type: 'string' } }, required: ['path'] },
    response_format: {
      type: 'object',
      properties: { content: { type: 'string' }, content_type: { type: 'string' } },
      required: ['content', 'content_type'],
    },
  },
)

for (const [path, { kind }] of Object.entries(ASSETS)) {
  iii
    .observe({ function_id: 'ade::ui::asset', args: { kind, path } }, 'wrapped::ui-content')
    .onStateChange((state, reason) => {
      if (state === 'error') console.error(`ui asset ${path} rejected: ${reason?.code} ${reason?.message ?? ''}`)
    })
}

console.log('wrapped worker connected')

const shutdown = async () => {
  await iii.shutdown()
  process.exit(0)
}
process.on('SIGINT', shutdown)
process.on('SIGTERM', shutdown)
