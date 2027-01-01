/** A question that is answered by pressing: how one is answered here, and how it is taken out of what somebody wrote. */
import { iii } from '@iii-dev/native-ui'
import { type Asking, choicesIn } from '../../ui/src/ask'
import { calledBy, namedAt } from '../../ui/src/names'
import type { Message, PersonRef } from './api'
import { act, call } from './api'
import { online } from './state'

const MOST = 999

/** Null: they thought better of it, or wrote no number. */
async function howMany(option: string, before: number | null): Promise<number | null> {
  const said = await iii.ui.prompt({
    title: 'How many?',
    message: option,
    initial: before ? String(before) : undefined,
    placeholder: `1 to ${MOST}`,
    confirm: 'Answer',
    keyboard: 'number',
  })
  if (said === null) return null
  const number = Number(said.trim())
  if (Number.isInteger(number) && number >= 1 && number <= MOST) return number
  iii.ui.toast(`Say how many: 1 to ${MOST}.`, 'error')
  return null
}

interface Press {
  option: number
  on: boolean
  number?: number
}
/** By the message: the answer that is on its way, and those that go after it. */
const presses = new Map<string, { now: Press; next: Press[] }>()

const isSame = (a: Press, b: Press) => a.option === b.option && a.on === b.on && a.number === b.number

/** The person pressed one of its answers. One that is theirs is taken back. */
export async function answerTo(m: Message, option: number): Promise<void> {
  const chosen = m.ask?.options[option]
  if (!m.ask || !chosen || m.seq === 0) return
  const { several, count } = m.ask
  const goes = presses.get(m.id)
  const last = goes && (goes.next[goes.next.length - 1] ?? goes.now)
  // Of one answer only: another that was pressed since took its place, whatever still stands there.
  const isMine = chosen.mine && (several || !last || last.option === option)
  let on = !isMine
  if (count && isMine) {
    const what = await iii.ui.actionMenu(null, {
      title: chosen.text,
      actions: [
        { label: 'Change how many', icon: 'hash' },
        { label: 'Take it back', icon: 'undo-2' },
      ],
    })
    if (what < 0) return
    on = what === 0
  }
  const number = on && count ? await howMany(chosen.text, chosen.my_number) : undefined
  if (number === null) return
  const press: Press = { option, on, ...(number ? { number } : {}) }
  const before = presses.get(m.id)
  if (before) {
    // Of one answer only the last press counts, of several each.
    const others = several ? before.next.filter((p) => p.option !== option) : []
    before.next = isSame(before.now, press) ? others : [...others, press]
    return
  }
  const all = { now: press, next: [] as Press[] }
  presses.set(m.id, all)
  for (let now: Press | undefined = press; now; now = all.next.shift()) {
    all.now = now
    await send(m.id, now)
  }
  presses.delete(m.id)
}

const send = (id: string, press: Press) =>
  act(async () => {
    const { message } = await call<{ message: Message | null }>('message::answer', { message: id, ...press })
    const now = message?.ask?.options[press.option]
    // The team's server refused it: the worker shows how it stands without it.
    if (now && now.mine !== press.on) throw new Error('Your answer did not get there. Press it again.')
    if (!online()) iii.ui.toast('Your answer goes out once the team can be reached.')
  })

/* in the field */

/** By all that people are called, for a sentence that begins with whom it asks. */
export const namesOf = (people: readonly PersonRef[]) =>
  people.flatMap(({ name, display_name }) => [name, display_name, display_name.split(' ')[0]])

/** Whom a sentence names, as they stand in it. */
function mentions(text: string, people: readonly PersonRef[]): string {
  const called = calledBy(people)
  const found: string[] = []
  for (let at = text.indexOf('@'); at >= 0; at = text.indexOf('@', at + 1)) {
    const who = namedAt(text, at + 1, called)
    if (who) found.push(text.slice(at, at + 1 + who.length))
  }
  return found.join(' ')
}

/** What stays in the field when a question was made of a sentence in it: the other words, and whom that one names. */
export function withoutQuestion(text: string, asking: Asking, people: readonly PersonRef[]): string {
  const names = namesOf(people)
  const isIt = (sentence: string) =>
    sentence.toLowerCase() === asking.question.toLowerCase() ||
    choicesIn(sentence, names, true)?.options.join('\n') === asking.options.join('\n')
  return text
    .split('\n')
    .map((line) =>
      (line.match(/\S.*?(?:[.!?](?=\s|$)|$)/g) ?? [])
        .map((sentence) => (isIt(sentence) ? mentions(sentence, people) : sentence))
        .filter(Boolean)
        .join(' '),
    )
    .join('\n')
    .trim()
}
