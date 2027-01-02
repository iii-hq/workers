import { getIiiClient } from '@/lib/iii-client'
import type { ItemAction } from '../types'

export { gotNoAnswer, problemOf } from './failure'

const LIST = '::items::list'

/** The workers that offer lists, by the name in front of `::items::list`. */
export async function findItemWorkers(): Promise<string[]> {
  const client = await getIiiClient()
  // Only these: all functions of an engine can be megabytes.
  const answer = await client.call<{ functions?: { function_id?: unknown }[] }>(
    'engine::functions::list',
    { search: LIST },
  )
  return (answer?.functions ?? [])
    .map(({ function_id }) => function_id)
    .filter((id): id is string => typeof id === 'string' && id.endsWith(LIST))
    .map((id) => id.slice(0, -LIST.length))
    .sort()
}

/** What an answer can't do without, by the contract; `[]` is a list. */
const NEEDS = {
  sources: ['sources[]'],
  list: ['items[]', 'problems[]', 'read_at'],
  read: [
    'item',
    'body',
    'talk[]',
    'can[]',
    'unread[]',
    'problems[]',
    'read_at',
  ],
  files: ['head_sha', 'files[]', 'threads[]', 'problems[]', 'read_at'],
  file: ['kind'],
  choices: ['choices[]', 'problems[]'],
  'merge-message': ['head_sha', 'messages[]'],
  reports: ['reports[]', 'problems[]', 'read_at'],
  report: ['report', 'read_at'],
}

export async function callWorker<Answer>(
  worker: string,
  name: keyof typeof NEEDS,
  input: object = {},
  timeoutMs?: number,
): Promise<Answer> {
  const client = await getIiiClient()
  const answer = await client.call<Answer>(
    `${worker}::items::${name}`,
    input as Record<string, unknown>,
    ...(timeoutMs ? [{ timeoutMs }] : []),
  )
  const fields = (answer ?? {}) as Record<string, unknown>
  const missing = NEEDS[name].find((need) =>
    need.endsWith('[]')
      ? !Array.isArray(fields[need.slice(0, -2)])
      : fields[need] == null,
  )
  // Filled up with an empty list it would say that there is nothing.
  if (missing)
    throw new Error(
      `Its worker answered “${name}” without “${missing.replace('[]', '')}”. It may be older or newer than this page.`,
    )
  return answer
}

type Fields = Record<string, unknown>

const isFields = (value: unknown): value is Fields =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/** Nothing filled in may change what it is about: what is fixed counts. */
function beside(filled: Fields, fixed: Fields): Fields {
  const both = { ...filled, ...fixed }
  for (const [name, value] of Object.entries(filled))
    if (isFields(value) && isFields(fixed[name]))
      both[name] = beside(value, fixed[name])
  return both
}

/**
 * What was filled in, beside the fixed part. A field with dots is one within
 * another: `fields.resolution.name` is `{ fields: { resolution: { name } } }`.
 */
export function inputOf(filled: Fields, fixed: Fields): Fields {
  let input: Fields = {}
  for (const [field, value] of Object.entries(filled)) {
    const one = field
      .split('.')
      .reduceRight<unknown>((within, name) => ({ [name]: within }), value)
    input = beside(one as Fields, input)
  }
  return beside(input, fixed)
}

/**
 * Does what an answer's `can` offers. Never repeated by itself: after a
 * failure the caller reads the item again and says what became of it.
 */
export async function runAction<Answer = unknown>(
  { function_id, input }: Pick<ItemAction, 'function_id' | 'input'>,
  extra: Record<string, unknown> = {},
): Promise<Answer> {
  const client = await getIiiClient()
  return client.call<Answer>(function_id, inputOf(extra, input))
}
