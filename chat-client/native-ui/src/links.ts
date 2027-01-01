/** Links to messages of this chat: said in words where they stand in a text, and opened here. */
import { createSignal, iii } from '@iii-dev/native-ui'
import { type LinkTo, readLink } from '../../ui/src/links'
import { call, type Linked, say } from './api'
import { personIn, showPerson } from './names'
import { joined } from './parts'
import { setOpen, setShown } from './state'
import { place } from './when'

const LINK =
  /(\]\(|<)?(https?:\/\/[^\s#()<>]+#\/worker\/chat-client\/chat-client\?context=[\w%.~-]+|iii:\/\/chat\/[\w-]+)/g

const idOf = (to: LinkTo) => to.message ?? to.conversation ?? ''
const [found, setFound] = createSignal<ReadonlyMap<string, string>>(new Map())

const ask = (to: LinkTo) =>
  call<Linked>('message::link', {
    ...(to.message ? { message: to.message } : { conversation: to.conversation }),
    ...place(),
  })

/** What would change the look of the words is written as it is. */
export const literal = (words: string) => words.replace(/[\\`*_[\]<>~|]/g, '\\$&')

/** Code stays as it was written. */
export const CODE = /(```[\s\S]*?(?:```|$)|`[^`\n]+`)/

/** The words with each link to a message as a link that says where it leads. One that has words of its own keeps them. */
export const withLinks = (text: string): string =>
  text.includes('/chat-client?context=') || text.includes('iii://chat/')
    ? text
        .split(CODE)
        .map((part, i) =>
          i % 2
            ? part
            : part.replace(LINK, (whole: string, before: string | undefined, href: string) => {
                const to = before ? null : readLink(href)
                return to ? `[${literal(found().get(idOf(to)) ?? 'a message')}](${href})` : whole
              }),
        )
        .join('')
    : text

const asked = new Set<string>()

/** Asks where the links of these texts lead, each once while the app runs. */
export function askLinks(texts: readonly string[]): void {
  for (const text of texts) {
    for (const [, , href] of text.matchAll(LINK)) {
      const to = readLink(href)
      if (!to || asked.has(idOf(to))) continue
      asked.add(idOf(to))
      void ask(to)
        .then((l) => joined(', ', l.title, l.person?.display_name, l.when))
        .catch((error) => {
          // It may be on its way here still.
          asked.delete(idOf(to))
          if (error?.code !== 'NOT_FOUND') return ''
          return `a ${to.message ? 'message' : 'conversation'} you cannot read`
        })
        .then((words) => words && setFound((now) => new Map(now).set(idOf(to), words)))
    }
  }
}

/**
 * Opens a message of a list where it stands: in its thread, or among those of its conversation. Going back leads to
 * the list again.
 */
export function showAt({ conversation, message, thread }: Place & { message: string }): void {
  void iii.nav.push(thread ? 'thread' : 'place', { conversation, message: thread ?? message, at: message })
}
type Place = { conversation: string; thread?: string | null }

/** Opens what a link names, wherever the person is in the app. Where that is, the worker says. */
export async function openTo(to: LinkTo): Promise<void> {
  try {
    const { conversation, message, thread } = await ask(to)
    if (message && thread) {
      showAt({ conversation, message, thread })
      return
    }
    if (message) setShown({ conversation, message })
    openConversation(conversation)
  } catch (error) {
    iii.ui.toast(say(error), 'error')
  }
}

export function openConversation(id: string): void {
  setOpen(id)
  iii.nav.popToRoot()
}

/** A press on a link in a text. */
export function openLink(href: string): void {
  const to = readLink(href)
  const person = personIn(href)
  if (to) void openTo(to)
  else if (person) showPerson(person)
  // The host takes no other scheme and asks before it opens one.
  else if (/^(https?|mailto):/i.test(href)) void iii.openUrl(href)
}
