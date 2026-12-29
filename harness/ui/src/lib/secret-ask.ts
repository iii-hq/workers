/**
 * What the secret card, the `secrets` worker and the harness say to each
 * other: the card object, the function names and the calls. A name that
 * changes there changes here and nowhere else.
 *
 * The value goes from the page to `secrets` and nowhere else. No function
 * here puts one into a harness call, and none passes on what an error says:
 * it could quote the value, so only its code is read.
 */

import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { errorCode, unwrapEnvelope } from '@iii-dev/console-ui/format'
import type { AskEntry } from './ask'

export type SecretIii = Pick<Host['iii'], 'call'>

export const SECRET_ASK_ID = 'harness::ask::secret'
/** How long a value for one use waits to be fetched. */
const ONCE_SECONDS = 3600
/** What `secrets` takes for one value. */
export const MAX_VALUE_BYTES = 64 * 1024

/** A lost reply is found out after this. The browser SDK holds a call back
 *  while there is no connection, and drops it when this time is up. */
const SAVE_TIMEOUT_MS = 10_000
const READ_TIMEOUT_MS = 5000

export interface SecretField {
  /** The variable the value goes into. */
  name: string
  label: string
  placeholder?: string
  /** Hidden while typed, with a button that shows it. */
  secret: boolean
  optional: boolean
}

/** The one command the value is for. */
export interface SecretCommand {
  command: string
  args: string[]
  /** Absolute. */
  cwd: string
}

/** The card object `secret` on the ask entry: what is asked for. */
export interface SecretAsk {
  label: string
  reason: string
  url?: string
  fields: SecretField[]
  /** The person opened it for a command that failed; no agent asked. */
  forFailedCall?: true
}

/** Where the value goes: what the card shows, and what it is saved with. */
export interface SecretTarget {
  requestId: string
  command: SecretCommand
  /** The worker that runs the command, or `null` when none does now. */
  reader: string | null
  /** Epoch milliseconds. */
  expiresAt?: number
}

export interface SecretAskView {
  questionId: string
  sessionId: string
  /** Not known for a card the person opened. */
  turnId?: string
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isText(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0
}

function parseField(value: unknown): SecretField | null {
  if (!isRecord(value) || !isText(value.name) || !isText(value.label)) return null
  return {
    name: value.name,
    label: value.label,
    ...(isText(value.placeholder) ? { placeholder: value.placeholder } : {}),
    secret: value.secret !== false,
    optional: value.optional === true,
  }
}

function parseCommand(value: unknown): SecretCommand | null {
  if (!isRecord(value) || !isText(value.command)) return null
  const { command, args, cwd } = value
  if (!Array.isArray(args) || !args.every((arg): arg is string => typeof arg === 'string')) return null
  if (typeof cwd !== 'string' || !/^(\/|[A-Za-z]:[\\/])/.test(cwd)) return null
  return { command, args, cwd }
}

const VARIABLE = /^[A-Z_][A-Z0-9_]{0,31}$/

/** The card object, or `null` for one that can't be read as a whole. */
export function parseSecretAsk(value: unknown): SecretAsk | null {
  if (!isRecord(value) || !isText(value.label)) return null
  if (!Array.isArray(value.fields) || value.fields.length === 0) return null
  const fields = value.fields.map(parseField)
  if (!fields.every((field) => field !== null)) return null
  if (!fields.every((field) => VARIABLE.test(field.name))) return null
  return {
    label: value.label,
    reason: typeof value.reason === 'string' ? value.reason : '',
    ...(isText(value.url) ? { url: value.url } : {}),
    ...(isText(value.for_call) ? { forFailedCall: true as const } : {}),
    fields,
  }
}

/**
 * Which entry a settled, accepted call opened, or `null` for any other result.
 * The card itself is drawn from the entry the harness keeps, never from what
 * stands in the chat.
 */
export function parseSecretView(message: Pick<FunctionCallMessage, 'functionId' | 'output'>): SecretAskView | null {
  const { output } = message
  if (!isRecord(output) || 'error' in output) return null
  const details = unwrapEnvelope(output)
  if (!isRecord(details) || details.status !== 'awaiting_answer') return null
  if (message.functionId !== SECRET_ASK_ID && details.secret == null) return null
  const { question_id, session_id, turn_id } = details
  if (!isText(question_id) || !isText(session_id)) return null
  return { questionId: question_id, sessionId: session_id, ...(isText(turn_id) ? { turnId: turn_id } : {}) }
}

/** The card object as the ask entry keeps it. */
export function secretOfEntry(entry: AskEntry | null | undefined): SecretAsk | null {
  return parseSecretAsk(entry?.secret)
}

/**
 * When a card's time is up by this device's clock. A clock that is outside
 * the card's own time while the harness still has it open is wrong: the card
 * then gets its whole span from now on, and the harness closes it in time.
 */
export function endsAt(expiresAt: number | undefined, askedAt: number | undefined, now: number): number | undefined {
  if (expiresAt === undefined || askedAt === undefined || (now >= askedAt && now < expiresAt)) return expiresAt
  return now + expiresAt - askedAt
}

/**
 * Asks the harness where the value of an open card goes. Throws for a refusal
 * and for an answer that can't be read as a whole: the person would allow
 * something the card doesn't show.
 */
export async function secretTarget(iii: SecretIii, { sessionId, questionId }: SecretAskView): Promise<SecretTarget> {
  const reply = await iii.call(
    'harness::ask::secret-card',
    { session_id: sessionId, question_id: questionId },
    { timeoutMs: READ_TIMEOUT_MS },
  )
  const command = isRecord(reply) ? parseCommand(reply.command) : null
  if (!isRecord(reply) || command === null || !isText(reply.request_id)) throw new Error('unreadable')
  if (reply.reader !== null && !isText(reply.reader)) throw new Error('unreadable')
  return {
    requestId: reply.request_id,
    command,
    reader: reply.reader,
    ...(typeof reply.expires_at === 'number' ? { expiresAt: reply.expires_at } : {}),
  }
}

/** Tells the harness that it is saved, or that the person declined. */
export function answerSecretAsk(iii: SecretIii, ids: SecretAskView, saved: boolean): Promise<unknown> {
  return iii.call(
    'harness::ask::answer',
    {
      session_id: ids.sessionId,
      question_id: ids.questionId,
      ...(ids.turnId ? { turn_id: ids.turnId } : {}),
      ...(saved ? { secret: { saved: true } } : { dismissed: true }),
      by: { channel: 'chat' },
    },
    { timeoutMs: SAVE_TIMEOUT_MS },
  )
}

/** A secret the person has saved: its name and where it is. */
export interface SavedSecret {
  name: string
  store: 'vault' | 'env'
  /** Where it is, for the person to read. */
  place: string
}

/** One value per field name, as typed; `open` for one that wasn't hidden.
 *  `from`: the saved secret `secrets` takes the value from. */
export type SecretValues = ReadonlyArray<
  { name: string; value: string; open?: true } | { name: string; from: Pick<SavedSecret, 'name' | 'store'> }
>

const KEEPERS: Readonly<Record<string, string>> = { onepassword: '1Password' }

/**
 * The saved secrets that have one of `names`, by name. Only name and place are
 * kept of what `secrets` answers. One a worker made for itself is not the
 * person's to hand out, and a variable that isn't set has nothing to hand out.
 * None where `secrets` can't hand out a saved one, `null` when it doesn't answer.
 */
export async function savedSecrets(iii: SecretIii, names: readonly string[]): Promise<Map<string, SavedSecret> | null> {
  const found = new Map<string, SavedSecret>()
  try {
    const reply = await iii.call('secrets::list', {}, { timeoutMs: READ_TIMEOUT_MS })
    if (!isRecord(reply) || reply.once_from !== true || !Array.isArray(reply.secrets)) return found
    for (const each of reply.secrets) {
      if (!isRecord(each) || !isText(each.name) || !names.includes(each.name) || each.created_by != null) continue
      const { name, store } = each
      if (store === 'vault') {
        const keeper = isText(each.backend) ? (KEEPERS[each.backend] ?? each.backend) : null
        found.set(name, { name, store, place: keeper === null ? 'encrypted in iii' : `in ${keeper}` })
      } else if (store === 'env' && isText(each.location) && !found.has(name)) {
        // A path, or the words "secrets worker environment".
        const file = /[\\/]/.test(each.location) ? each.location.split(/[\\/]/).pop() : undefined
        found.set(name, { name, store, place: file ? `in ${file}` : "in the secrets worker's environment" })
      }
    }
  } catch {
    // Then the person types it, as without this.
    return null
  }
  return found
}

export async function saveOnce(iii: SecretIii, target: SecretTarget, fields: SecretValues): Promise<void> {
  await iii.call(
    'secrets::once::set',
    {
      request_id: target.requestId,
      reader: target.reader,
      expires_in_s: ONCE_SECONDS,
      // The command has to bring the same object to get the value: what the
      // card shows, and nothing it doesn't.
      fields: fields.map((field) => ({ ...field, for: { ...target.command, var: field.name } })),
    },
    { timeoutMs: SAVE_TIMEOUT_MS },
  )
}

export type OnceState = 'unknown' | 'saved' | 'used' | 'expired' | 'forgotten'
const ONCE_STATES: readonly unknown[] = ['unknown', 'saved', 'used', 'expired', 'forgotten']

/** Whether a value has arrived for this request; `null` when `secrets` isn't
 *  there or is from before one-use values. */
export async function onceState(iii: SecretIii, requestId: string): Promise<OnceState | null> {
  let reply: unknown
  try {
    reply = await iii.call('secrets::once::status', { request_id: requestId }, { timeoutMs: READ_TIMEOUT_MS })
  } catch (error) {
    if (failureCode(error) === 'function_not_found') return null
    throw error
  }
  if (!isRecord(reply) || !ONCE_STATES.includes(reply.state)) throw new Error('unreadable')
  return reply.state as OnceState
}

/** The name of the harness that runs the chat, or `null` for iii's own chats
 *  and when nobody can say. */
export async function askingHarness(iii: SecretIii, sessionId: string): Promise<string | null> {
  try {
    const session = await iii.call('session::get', { session_id: sessionId }, { timeoutMs: READ_TIMEOUT_MS })
    const meta = isRecord(session) && isRecord(session.meta) ? session.meta : {}
    const id = [meta.harness, isRecord(meta.metadata) ? meta.metadata.agent : undefined].find(isText)
    if (id === undefined || id === 'iii') return null
    const reply = await iii.call('harness::harnesses::list', {}, { timeoutMs: READ_TIMEOUT_MS })
    const rows: unknown[] = isRecord(reply) && Array.isArray(reply.harnesses) ? reply.harnesses : []
    const row = rows.find((each) => isRecord(each) && each.id === id)
    return isRecord(row) && isText(row.name) ? row.name : null
  } catch {
    return null
  }
}

/** An error's code. Never its text, which can hold what was sent. */
export function failureCode(error: unknown): string | undefined {
  const code = errorCode(error)
  return code?.toLowerCase() === 'function_not_found' ? 'function_not_found' : code
}

const FAILURES: Readonly<Record<string, string>> = {
  ONCE_FULL: 'Too many secrets are waiting to be used. Try again later.',
  INVALID_REQUEST: "The secrets worker doesn't take it like this.",
  KEY_UNAVAILABLE: "The secrets worker can't open its store. Check it in Settings.",
  KEY_MISMATCH: "The secrets worker can't open its store. Check it in Settings.",
  SECRET_FORBIDDEN: "This page isn't allowed to save secrets.",
  SECRET_NOT_FOUND: "A saved secret you chose isn't there any more. Type it instead.",
  function_not_found: "The secrets worker isn't running, or it's too old for this.",
}

/** Why saving failed, in fixed words. */
export function failureText(code: string | undefined): string {
  return (code !== undefined && Object.hasOwn(FAILURES, code) && FAILURES[code]) || 'It could not be saved. Try again.'
}

/** Whether `secrets` itself refused, so that nothing was written. */
export function refused(code: string | undefined): boolean {
  return code !== undefined && Object.hasOwn(FAILURES, code)
}
