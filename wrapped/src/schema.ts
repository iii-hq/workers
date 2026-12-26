/** The contract of `wrapped::report`, as the engine registers it. `tests/schema.test.ts` holds the report to it. */
import type { Family, Title } from './report/types.ts'

type Schema = Record<string, unknown>

const string = { type: 'string' }
const integer = { type: 'integer', minimum: 0 }
const number = { type: 'number', minimum: 0 }
const share = { type: 'number', minimum: 0, maximum: 1 }
const time = { type: 'integer', description: 'Milliseconds since 1970.' }
const day = {
  type: 'string',
  pattern: '^\\d{4}-\\d{2}-\\d{2}$',
  description: 'A day on the person’s clock. It starts at 6 AM.',
}
// The compiler refuses these two when a value is missing here, or gone there.
const FAMILIES = { claude: true, gpt: true, gemini: true, grok: true, other: true } satisfies Record<Family, true>
const TITLES = {
  airTrafficController: true,
  middleManager: true,
  absenteeBoss: true,
  speedrunner: true,
  nightShift: true,
  openingShift: true,
  weekendWarrior: true,
  freeAgent: true,
  regular: true,
} satisfies Record<Title, true>

const family = { type: 'string', enum: Object.keys(FAMILIES) }

const list = (items: Schema, rest: Schema = {}) => ({ type: 'array', items, ...rest })
/** Every property is always there, except for the optional ones. */
const object = (properties: Record<string, Schema>, optional: Record<string, Schema> = {}, rest: Schema = {}) => ({
  type: 'object' as const,
  properties: { ...properties, ...optional },
  required: Object.keys(properties),
  additionalProperties: false,
  ...rest,
})

const model = object({ name: string, family }, {}, { description: 'A model whose name is public.' })
const promptsOfDays = list(object({ day, prompts: integer }))
const span = { startedAt: time, endedAt: time }

const report = object(
  {
    year: integer,
    unit: { type: 'string', enum: ['month', 'week', 'day'], description: 'How much time one bar covers.' },
    since: { type: ['string', 'null'], description: 'The first day with a prompt; null without any.' },
    prompts: integer,
    settledThreads: { ...integer, description: 'Chats archived in the year.' },
    daily: { ...promptsOfDays, description: 'Every active day, oldest first.' },
    peakAgents: { ...integer, description: 'Most agents working at the same moment.' },
    title: { type: 'string', enum: Object.keys(TITLES) },
    titleValue: { ...number, description: 'What earned the title: a count, minutes for a prompt, or a share.' },
  },
  {
    families: list(
      object({
        start: day,
        shares: {
          type: ['object', 'null'],
          propertyNames: family,
          additionalProperties: share,
          description: 'Shares of the prompts by family; null when the period has too little to show.',
        },
      }),
    ),
    mainModel: object(
      {
        days: list(object({ day, model: string })),
        ranking: list(object({ model, days: integer }), { description: 'Most days first.' }),
      },
      {},
      { description: 'The most prompted model of each day.' },
    ),
    handoffs: list(object({ from: model, to: model, tasks: integer }), {
      description: 'Tasks one model handed to another, most first.',
    }),
    promptsPerDay: object(
      {
        bars: list(object({ start: day, value: { type: ['number', 'null'] } })),
        peak: { ...integer, description: 'Index of the highest bar.' },
        latest: { ...integer, description: 'Index of the newest bar.' },
        changedFrom: { type: ['integer', 'null'], description: 'Index of the oldest bar, when it changed much since.' },
      },
      {},
      { description: 'Prompts on an average active day, for each period.' },
    ),
    hours: object(
      {
        prompts: list(integer, { minItems: 24, maxItems: 24, description: 'By hour of the day, midnight first.' }),
        busiest: integer,
      },
      { quiet: object({ from: integer, length: integer }) },
    ),
    peak: object({ at: time, spans: list(object(span)) }, {}, { description: 'When most agents were at work.' }),
    longestThread: object({ threadId: string, prompts: integer, days: promptsOfDays }),
    away: object(
      { ...span, agentHours: number, spans: list(object({ ...span, threadId: string })) },
      {},
      { description: 'The break between two prompts in which agents worked the most.' },
    ),
    workday: object(
      { day, agentHours: number, threads: list(object({ threadId: string, hours: number })) },
      {},
      { description: 'The day agents worked the most hours between them, when that is more than a day has.' },
    ),
    spend: object(
      {
        since: day,
        until: day,
        totalUsd: number,
        models: list(object({ model, usd: number }), { maxItems: 3 }),
        restUsd: number,
      },
      {
        peakDay: object({ day, usd: number }),
        contrast: object({ promptFamily: family, spendFamily: family, spendShare: share }),
      },
      { description: 'What the answers with a known price cost at API prices, from $20 on.' },
    ),
  },
  { description: 'The numbers of one year. A part is missing when there is too little for it.' },
)

export const REQUEST = {
  type: 'object' as const,
  properties: {
    year: { type: 'integer', description: 'Defaults to this year, and in January to the year that ended.' },
    time_zone: { type: 'string', description: 'The person’s IANA time zone. UTC without one.' },
  },
  // The engine adds fields of its own to every call, such as `_caller_worker_id`.
  patternProperties: { '^_': {} },
  additionalProperties: false,
}

export const RESPONSE = object({
  report,
  titles: {
    type: 'object',
    additionalProperties: string,
    description: 'Titles of the chats the report points at, by id.',
  },
  unread_chats: { ...integer, description: 'Chats that could not be read, and are not counted.' },
})
