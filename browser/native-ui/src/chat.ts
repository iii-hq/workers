/** What a person says of a page to the agent that works on it: it goes to the Chat's field, and they send it. */

import { createSignal, iii } from '@iii-dev/native-ui'
import { browser, type Conversation } from './api'
import { sessionOf, since } from './state'

/** The conversation of tab `id`: whose agent has the page, else whose opened it. */
const talkOf = (id: string): Conversation | undefined => {
  const s = sessionOf(id)
  return s?.holder?.conversation ?? s?.conversation
}

/** How this iii app takes a text there: into that conversation, into a new one, or as a copy to paste. */
const wayOf = (talk: Conversation | undefined): 'open' | 'start' | 'copy' =>
  talk ? (since(9) ? 'open' : 'copy') : since(6) ? 'start' : 'copy'

/** `Ask Checkout redesign to fix it`, or what happens where a text can't go there. */
export function askWords(id: string, what: string): string {
  const talk = talkOf(id)
  if (wayOf(talk) === 'copy') return 'Copy for the chat'
  return `Ask ${talk ? (talk.name ?? 'its agent') : 'an agent'} to ${what}`
}

/** Whether a text is on its way there: the app asks the engine for the conversation first. */
const [asking, setAsking] = createSignal(false)

export { asking }

/** The profile may have closed since the person opened the page or tried the chat. */
async function mayAsk(id: string): Promise<boolean> {
  const tab = sessionOf(id)
  if (!tab) return false
  const profile = tab.profile?.id ?? 'default'
  const allowed = tab.incognito || (await browser.profiles()).some((p) => p.id === profile && p.agents === true)
  if (!iii.env.visible || !sessionOf(id)) return false
  if (!allowed) iii.ui.toast("Can't ask an agent about this profile", 'error')
  return allowed
}

/** Takes `text` to the Chat. False: it is only copied, for there is nowhere to write it. */
export async function ask(id: string, text: string): Promise<boolean> {
  if (asking()) {
    // The buttons for it turn meanwhile; a menu and the keyboard's own key don't.
    iii.ui.toast('The chat is still opening')
    return false
  }
  const talk = talkOf(id)
  const way = wayOf(talk)
  setAsking(true)
  try {
    if (!(await mayAsk(id))) return false
    if (way === 'open' && talk && (await iii.chat.open(talk.id, { text }))) return true
    if (way === 'start' && (await iii.chat.start(text))) return true
  } catch {
    // The conversation is gone, or nobody can write in it.
  } finally {
    setAsking(false)
  }
  // The person left before it opened: nothing of theirs is touched.
  if (!iii.env.visible || (way !== 'copy' && !(await mayAsk(id)))) return false
  await iii.clipboard.writeText(text)
  iii.ui.toast(way === 'copy' ? 'Copied for the chat' : "Couldn't open the chat. It is copied, to paste there")
  return false
}
