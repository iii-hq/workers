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
  /** Background commands that end. */
  commands: number
  unread?: ('chats' | 'commands')[]
}

const NOTHING: Interruptions = { chats: [], commands: 0 }
/** Every name a sentence gives; the others are counted. */
const NAMED = 3
/** The question waits for this answer, so it can't take long. */
const READ_TIMEOUT_MS = 3_000

/** The workers `names` run: a container may have another name than its package. */
export function workersOf(
  names: readonly string[],
  declared: readonly DeclaredContainer[],
): string[] {
  const all = names.flatMap((name) => {
    const container = declared.find((c) => c.name === name)
    const reference =
      container?.source === 'package' ? container.ref.split('/').pop() : null
    return reference ? [name, reference] : [name]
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
 * says nothing: the question is then what it was before.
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
    if (isFunctionNotFound(error)) return NOTHING
    return {
      ...NOTHING,
      unread: workers.includes('ide') ? ['chats', 'commands'] : ['chats'],
    }
  }
}

/** Whether something is lost, so that a restart asks first where it didn't. */
export function losesSomething(found: Interruptions): boolean {
  return (
    found.commands > 0 || found.chats.some((chat) => chat.effect !== 'goes_on')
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

/** What a person reads before they agree: one sentence for each thing that happens. */
export function interruptionSentences(
  found: Interruptions,
  stop: boolean,
): string[] {
  const of = (effect: Chat['effect']) =>
    found.chats.filter((chat) => chat.effect === effect)
  const sentences: string[] = []

  const ends = of('ends')
  if (ends.length) {
    const waiting = ends.filter((chat) => chat.waiting).length
    sentences.push(
      ends.length === 1
        ? `${listed(ends)} ${waiting ? 'waits for your answer' : 'is working'}. This ends it, and it doesn't go on by itself.`
        : `${ends.length} chats are working: ${listed(ends)}. This ends them, and they don't go on by themselves.`,
    )
    if (ends.length > 1 && waiting)
      sentences.push(
        waiting === 1
          ? '1 of them waits for your answer.'
          : `${waiting} of them wait for your answer.`,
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
        ? '1 background command ends.'
        : `${found.commands} background commands end.`,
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
  if (found.unread?.includes('commands'))
    sentences.push("Couldn't check for background commands.")
  return sentences
}
