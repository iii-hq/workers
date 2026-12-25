import { getIiiClient } from '@/lib/iii-client'

/**
 * `/` commands that workers bring (`ade/skills/commands.md`): a function whose
 * registration metadata has a `command` descriptor is one. It is called with
 * what the person wrote after the command, and answers with words for the
 * composer or a line for the chat. It never sends anything itself.
 */

export interface WorkerCommand {
  /** What is typed after the `/`, without the worker's name. */
  name: string
  description: string
  worker: string
  functionId: string
}

export interface WorkerCommandAnswer {
  /** Goes into the composer, for the person to read and send. */
  insert?: string
  /** One line in the chat. */
  notice?: string
}

const NAME = /^[a-z][a-z0-9-]{0,39}$/
const WORKER = /^[a-z0-9][\w-]{0,63}$/i
const MAX_DESCRIPTION = 200
const MAX_INSERT = 20_000
const MAX_NOTICE = 1_000
const RUN_TIMEOUT_MS = 60_000

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {}
}

/** A worker's text, for one line: no line breaks, no end in sight cut off. */
function line(value: unknown, max: number): string {
  if (typeof value !== 'string') return ''
  const text = value.replace(/\s+/g, ' ').trim()
  return text.length > max ? `${text.slice(0, max - 1)}…` : text
}

/** The commands in an `engine::functions::list` answer, in a fixed order. */
export function parseWorkerCommands(response: unknown): WorkerCommand[] {
  const rows = record(response).functions
  if (!Array.isArray(rows)) return []
  return rows
    .flatMap((row): WorkerCommand[] => {
      const { function_id, worker_name, metadata } = record(row)
      const { name, description, hint } = record(record(metadata).command)
      if (typeof function_id !== 'string' || typeof name !== 'string') return []
      // A worker that gave itself no name is called after its computer
      // (`host:123`), which nobody can type.
      const worker = [worker_name, function_id.split('::')[0]].find(
        (name): name is string => typeof name === 'string' && WORKER.test(name),
      )
      if (!worker) return []
      // `/skill:name` is a skill.
      if (worker.toLowerCase() === 'skill') return []
      if (!NAME.test(name)) return []
      const says = line(description, MAX_DESCRIPTION)
      const wants = line(hint, 60)
      return [
        {
          name,
          description: wants ? `${says} (${wants})` : says,
          worker,
          functionId: function_id,
        },
      ]
    })
    .sort((a, b) => a.functionId.localeCompare(b.functionId))
}

export async function fetchWorkerCommands(): Promise<WorkerCommand[]> {
  const client = await getIiiClient()
  return parseWorkerCommands(
    await client.call('engine::functions::list', { include_internal: true }),
  )
}

/** The names a worker's command gives way to: those of iii and of the chat's
 *  agent. Null while the agent's are not known. */
export type TakenNames = ReadonlySet<string> | null

/**
 * How `command` is written: `/name`, or `/worker:name` when somebody else has,
 * or may have, a command of that name.
 */
export function workerCommandText(
  command: WorkerCommand,
  all: readonly WorkerCommand[],
  taken: TakenNames,
): string {
  const shared = all.some(
    (other) => other !== command && other.name === command.name,
  )
  return !taken || shared || taken.has(`/${command.name}`)
    ? `/${command.worker}:${command.name}`
    : `/${command.name}`
}

export type FoundWorkerCommand =
  | { command: WorkerCommand; rest: string }
  /** Several workers have it, and nobody said which. */
  | { choices: string[] }

const LEADING = /^\s*(\/[\w:-]+)(?:\s+([\s\S]*))?$/

/** The word a message leads with that could be a command, and what follows. */
export function leadingCommand(
  text: string,
): { word: string; rest: string } | null {
  const [, word, rest] = LEADING.exec(text) ?? []
  return word ? { word: word.toLowerCase(), rest: rest ?? '' } : null
}

/** The worker command a message leads with, and what was written after it. */
export function findWorkerCommand(
  text: string,
  all: readonly WorkerCommand[],
  taken: TakenNames,
): FoundWorkerCommand | null {
  const leading = leadingCommand(text)
  if (!leading || taken?.has(leading.word)) return null
  const { word, rest } = leading
  const command = all.find(
    (c) =>
      word === `/${c.worker}:${c.name}`.toLowerCase() ||
      word === workerCommandText(c, all, taken).toLowerCase(),
  )
  if (command) return { command, rest }
  // The agent may mean something by it.
  if (!taken) return null
  const choices = all
    .filter((c) => `/${c.name}` === word)
    .map((c) => workerCommandText(c, all, taken))
  return choices.length > 0 ? { choices } : null
}

/** Runs it for the person in the chat `sessionId`. */
export async function runWorkerCommand(
  command: WorkerCommand,
  text: string,
  sessionId: string,
): Promise<WorkerCommandAnswer> {
  const client = await getIiiClient()
  const answer = record(
    await client.call(
      command.functionId,
      { text, session_id: sessionId },
      { timeoutMs: RUN_TIMEOUT_MS },
    ),
  )
  const insert = answer.insert ?? ''
  // Never a part of it: nobody would see that the rest is missing.
  if (typeof insert !== 'string') {
    throw new Error('its answer has an `insert` that is no text.')
  }
  if (insert.length > MAX_INSERT) {
    throw new Error(
      `its answer has ${insert.length} characters for the composer, and at most ${MAX_INSERT} are allowed.`,
    )
  }
  const notice = line(answer.notice, MAX_NOTICE)
  return {
    ...(insert.trim() ? { insert } : {}),
    ...(notice ? { notice } : {}),
  }
}
