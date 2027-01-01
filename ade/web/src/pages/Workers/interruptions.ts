import { isFunctionNotFound } from '@/lib/errors'
import type { ExtensionIii } from '@/types/injectable-ui'
import type { DeclaredContainer } from './compose-api'

/** What `harness::restart::preview` answers. */
export type Interruptions = {
  chats: {
    session_id: string
    title: string
    /** The name of the harness the chat runs in. */
    harness: string
    effect: 'ends' | 'may_end' | 'call_cut' | 'goes_on'
    /** The kind of its open card. */
    waiting?: string
  }[]
  /** Background commands that stop or lose their output and Stop button. */
  commands: number
  /** Open terminals that close. */
  terminals: number
  unread?: ('chats' | 'commands' | 'terminals')[]
}

const NOTHING: Interruptions = { chats: [], commands: 0, terminals: 0 }
/** Every name a sentence gives; the others are counted. */
const NAMED = 3
/** The question waits for this answer, so it can't take long. */
const READ_TIMEOUT_MS = 5_000

/** The workers `names` run: a container may have another name than its package or folder. */
export function workersOf(
  names: readonly string[],
  declared: readonly DeclaredContainer[],
): string[] {
  const all = names.flatMap((name) => {
    // A path is the worker's folder, or the manifest in it.
    const reference = declared
      .find((c) => c.name === name)
      ?.ref.replace(/\/[^/]+\.(toml|ya?ml|json)$/, '')
    const worker = reference?.split('/').filter(Boolean).pop()
    return worker ? [name, worker] : [name]
  })
  return [...new Set(all)]
}

/** `name` and everything that stops with it: what needs it, and what needs that. */
export function withDependents(
  name: string,
  declared: readonly DeclaredContainer[],
): string[] {
  const names = [name]
  for (const current of names)
    for (const container of declared)
      if (
        container.start_after.includes(current) &&
        !names.includes(container.name)
      )
        names.push(container.name)
  return names
}

/**
 * What stopping (`stop`) or restarting `workers` would interrupt now. A
 * harness that isn't there runs no chats, and one that predates the function
 * can't say: only what the ide itself would end is then left open.
 */
export async function readInterruptions(
  iii: Pick<ExtensionIii, 'call'>,
  workers: readonly string[],
  stop: boolean,
): Promise<Interruptions> {
  try {
    return await iii.call<Interruptions>(
      'harness::restart::preview',
      { workers, stop },
      { timeoutMs: READ_TIMEOUT_MS },
    )
  } catch (error) {
    const chats = isFunctionNotFound(error) ? [] : ['chats' as const]
    const ide = workers.includes('ide')
      ? ['commands' as const, 'terminals' as const]
      : []
    return { ...NOTHING, unread: [...chats, ...ide] }
  }
}

/** Whether something is lost, or could be, so that a restart asks where it didn't. */
export function mayLose(found: Interruptions): boolean {
  return (
    found.commands > 0 ||
    found.terminals > 0 ||
    !!found.unread?.length ||
    found.chats.some((chat) => chat.effect !== 'goes_on')
  )
}

/** Whether waiting helps: a chat would be cut off now, or may be. A terminal never ends by itself. */
export function worthWaiting(found: Interruptions): boolean {
  return (
    !!found.unread?.includes('chats') ||
    found.chats.some((chat) => chat.effect !== 'goes_on')
  )
}

type Chat = Interruptions['chats'][number]

function named(chat: Chat): string {
  const title = chat.title.trim()
  return `${title ? `“${title}”` : 'A chat without a name'} (${chat.harness})`
}

function listed(chats: readonly Chat[]): string {
  const names = chats.slice(0, NAMED).map(named)
  const more = chats.length - names.length
  if (more > 0) names.push(`${more} more`)
  const last = names.pop()
  return names.length ? `${names.join(', ')} and ${last}` : (last ?? '')
}

/** What a person reads before they agree: one line for each thing that happens. */
export function interruptionSentences(
  found: Interruptions,
  stop: boolean,
): string[] {
  const of = (effect: Chat['effect']) =>
    found.chats.filter((chat) => chat.effect === effect)
  const sentences: string[] = []

  const ends = of('ends')
  const waiting = ends.filter((chat) => chat.waiting).length
  if (ends.length === 1)
    sentences.push(
      waiting
        ? `${listed(ends)} waits for your answer. Its question goes away, and it doesn't go on by itself.`
        : `${listed(ends)} stops working and doesn't go on by itself.`,
    )
  if (ends.length > 1) {
    const questions =
      waiting === 1
        ? ' 1 of them waits for your answer, and its question goes away.'
        : ` ${waiting} of them wait for your answer, and their questions go away.`
    sentences.push(
      `${ends.length} chats stop working and don't go on by themselves: ${listed(ends)}.${waiting ? questions : ''}`,
    )
  }
  const mayEnd = of('may_end')
  if (mayEnd.length) sentences.push(`${listed(mayEnd)} may end with an error.`)
  const cut = of('call_cut')
  if (cut.length)
    sentences.push(
      cut.length === 1
        ? `${listed(cut)} loses the call it is making, then goes on.`
        : `${listed(cut)} lose the calls they are making, then go on.`,
    )
  if (found.commands)
    sentences.push(
      found.commands === 1
        ? '1 background command may stop. You lose its output and Stop button.'
        : `${found.commands} background commands may stop. You lose their output and Stop buttons.`,
    )
  if (found.terminals)
    sentences.push(
      found.terminals === 1
        ? '1 open terminal closes.'
        : `${found.terminals} open terminals close.`,
    )
  const goesOn = of('goes_on')
  if (goesOn.length) {
    const one = goesOn.length === 1
    sentences.push(
      stop
        ? `${listed(goesOn)} ${one ? 'waits' : 'wait'} until the harness runs again.`
        : `${listed(goesOn)} ${one ? 'pauses and goes on by itself' : 'pause and go on by themselves'}.`,
    )
  }
  if (found.unread?.includes('chats'))
    sentences.push("Couldn't check which chats are working.")
  const running = [
    found.unread?.includes('commands') ? 'background commands' : '',
    found.unread?.includes('terminals') ? 'open terminals' : '',
  ].filter(Boolean)
  if (running.length)
    sentences.push(`Couldn't check for ${running.join(' and ')}.`)
  return sentences
}
