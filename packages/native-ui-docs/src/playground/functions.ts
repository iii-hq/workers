import type { Checked, Lab } from './lab'
import type { FunctionSpec, WorkerId } from './types'

/** One app the model wrote that ran. */
export interface Version {
  n: number
  title: string
  source: string
  checked: Checked
}

/** What the functions work on: the file as it stands, and who hears of a version that runs. */
export interface Desk {
  title: string
  source: string
  lab: Lab
  theme: () => 'light' | 'dark'
  onChecked: (title: string, source: string, checked: Checked) => void
}

export interface Answer {
  text: string
  failed: boolean
}

const text = (description: string) => ({ type: 'string', description })

/** The functions the turn's policy allows: the harness runs no other. */
export const FUNCTIONS: (FunctionSpec & { worker: WorkerId })[] = [
  {
    id: 'app::write',
    worker: 'app',
    description:
      'Writes the whole app, compiles it and runs it once. Answers with an outline of the screen, or with what is wrong and where. The person sees it as soon as it runs.',
    input: {
      type: 'object',
      properties: {
        title: text('What the app is, in two or three words'),
        source: text('The whole file app.tsx'),
      },
      required: ['title', 'source'],
      additionalProperties: false,
    },
  },
  {
    id: 'app::edit',
    worker: 'app',
    description:
      'Changes the app by replacing pieces of its file, in order, then compiles and runs it as app::write does. Use it for any change that leaves most of the file as it is.',
    input: {
      type: 'object',
      properties: {
        edits: {
          type: 'array',
          items: {
            type: 'object',
            properties: {
              find: text('Text that is in the file exactly once, with its spaces and line breaks'),
              replace: text('What goes in its place'),
            },
            required: ['find', 'replace'],
            additionalProperties: false,
          },
        },
      },
      required: ['edits'],
      additionalProperties: false,
    },
  },
  {
    id: 'docs::read',
    worker: 'docs',
    description: "Reads components' pages: every prop with what it takes, events, notes and examples.",
    input: {
      type: 'object',
      properties: { names: { type: 'array', items: { type: 'string' }, description: 'Up to four component names' } },
      required: ['names'],
      additionalProperties: false,
    },
  },
]

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)
const bad = (why: string): Answer => ({ text: why, failed: true })

/** Runs a call. Its input comes from a model: every field is checked before it is used. */
export async function dispatch(desk: Desk, fn: string, input: unknown): Promise<Answer> {
  if (!isRecord(input)) return bad('The input must be a JSON object.')
  if ('INVALID_JSON' in input) return bad(JSON.stringify(input))
  if (fn === 'app::write') {
    if (typeof input.source !== 'string' || !input.source.trim()) return bad('app::write takes { title, source }.')
    const title = typeof input.title === 'string' && input.title.trim() ? input.title.trim() : desk.title
    return check(desk, title, input.source)
  }
  if (fn === 'app::edit') {
    const { edits } = input
    if (!Array.isArray(edits) || !edits.length) return bad('app::edit takes { edits: [{ find, replace }] }.')
    if (!desk.source) return bad('There is no app yet: write it with app::write.')
    let { source } = desk
    for (const [i, e] of edits.entries()) {
      if (!isRecord(e) || typeof e.find !== 'string' || typeof e.replace !== 'string' || !e.find)
        return bad(`Edit ${i + 1} takes { find, replace }. Nothing was changed.`)
      const times = source.split(e.find).length - 1
      if (times !== 1)
        return bad(
          `Edit ${i + 1}: its find is in the file ${times === 0 ? 'nowhere' : `${times} times`}; it must be there once. Nothing was changed.`,
        )
      source = source.replace(e.find, () => e.replace as string)
    }
    return check(desk, desk.title, source)
  }
  if (fn === 'docs::read') {
    if (!Array.isArray(input.names) || !input.names.length) return bad('docs::read takes { names: ["Chart"] }.')
    const { COMPONENT_NAMES, readDocs } = await import('./guide')
    const names = input.names.filter((n): n is string => typeof n === 'string').slice(0, 4)
    const pages = names.map(
      (n) => readDocs(n) ?? `# ${n}\n\nNo such component. There are: ${COMPONENT_NAMES.join(', ')}.`,
    )
    return { text: pages.join('\n\n---\n\n'), failed: false }
  }
  // The policy fails closed: a name that isn't in the list is refused, whatever the model believes.
  return bad(`${fn} is not allowed in this session. Allowed: ${FUNCTIONS.map((f) => f.id).join(', ')}.`)
}

async function check(desk: Desk, title: string, source: string): Promise<Answer> {
  // What was written stays, right or wrong: the next app::edit is about it.
  desk.title = title
  desk.source = source
  const checked = await desk.lab.check(source, desk.theme())
  desk.onChecked(title, source, checked)
  const warnings = checked.warnings.length ? `\n\nAlso:\n${checked.warnings.map((w) => `- ${w}`).join('\n')}` : ''
  if (!checked.ok) {
    const where = checked.stage === 'compile' ? 'It does not compile' : 'It compiles, and then fails as it runs'
    return bad(`${where}:\n${checked.problems.map((p) => `- ${p}`).join('\n')}${warnings}`)
  }
  return {
    text: `It runs. ${checked.nodes} nodes on the screen:\n${checked.outline}${warnings}`,
    failed: false,
  }
}
