/** What a person says of a page to the agent that works on it: it goes to the Chat's field, and they send it. */

import { createSignal, iii } from '@iii-dev/native-ui'
import { browser, type Conversation, type Recording } from './api'
import { sessionOf, since } from './state'

/** The conversation of tab `id`: whose agent has the page, else whose opened it. */
export const talkOf = (id: string): Conversation | undefined => {
  const s = sessionOf(id)
  return s?.holder?.conversation ?? s?.conversation
}

/** How this iii app takes a text there: into that conversation, into a new one, or as a copy to paste. */
const wayOf = (talk: Conversation | undefined): 'open' | 'start' | 'copy' =>
  talk ? (since(9) ? 'open' : 'copy') : since(6) ? 'start' : 'copy'

/** `Ask Checkout redesign to fix it`, or what happens where a text can't go there. */
export const askWords = (id: string, what: string): string => wordsFor(talkOf(id), (name) => `Ask ${name} to ${what}`)

/** What `says` of the agent of `talk`, or what happens where a text can't go there. */
export const wordsFor = (talk: Conversation | undefined, says: (name: string) => string): string =>
  wayOf(talk) === 'copy' ? 'Copy for the chat' : says(talk ? (talk.name ?? 'its agent') : 'an agent')

/** Whether a text is on its way there: the app asks the engine for the conversation first. */
const [asking, setAsking] = createSignal(false)

export { asking }

/** A recording keeps its profile even after its tab is gone. */
type Source = string | Recording

/** The profile may have closed since the person opened the page or tried the chat. */
async function mayAsk(source: Source): Promise<boolean> {
  const page = typeof source === 'string' ? sessionOf(source) : source
  if (!page) return false
  const profile = (typeof page.profile === 'string' ? page.profile : page.profile?.id) ?? 'default'
  const allowed = page.incognito || (await browser.profiles()).some((p) => p.id === profile && p.agents === true)
  if (!iii.env.visible || (typeof source === 'string' && !sessionOf(source))) return false
  if (!allowed) iii.ui.toast("Can't ask an agent about this profile", 'error')
  return allowed
}

/** Takes `text` to the Chat for the agent of tab `id`. */
export const ask = (id: string, text: string): Promise<boolean> => tell(id, talkOf(id), text)

/** The same for conversation `talk`, or for a new one. */
export async function tell(source: Source, talk: Conversation | undefined, text: string): Promise<boolean> {
  if (asking()) {
    // The buttons for it turn meanwhile; a menu and the keyboard's own key don't.
    iii.ui.toast('The chat is still opening')
    return false
  }
  const way = wayOf(talk)
  setAsking(true)
  try {
    if (!(await mayAsk(source))) return false
    if (way === 'open' && talk && (await iii.chat.open(talk.id, { text }))) return true
    if (way === 'start' && (await iii.chat.start(text))) return true
  } catch {
    // The conversation is gone, or nobody can write in it.
  } finally {
    setAsking(false)
  }
  // The person left before it opened: nothing of theirs is touched.
  if (!iii.env.visible || (way !== 'copy' && !(await mayAsk(source)))) return false
  await iii.clipboard.writeText(text)
  iii.ui.toast(way === 'copy' ? 'Copied for the chat' : "Couldn't open the chat. It is copied, to paste there")
  return false
}
