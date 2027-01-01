/** Reminders that are due while the app is open. Each stands in Later, too. */
import { createEffect, createRoot, iii, on } from '@iii-dev/native-ui'
import { laterPlace, laterWords } from '../../ui/src/telling'
import { hear, type LaterItem } from './api'
import { showAt } from './links'
import { named } from './names'

/** A toast is over by then, whether or not the app says so. */
const OVER = 10_000

/** Those that nobody was told of here yet: the worker says each once. */
let waiting: LaterItem[] = []
let telling = false

function wordsOf(it: LaterItem) {
  const words = named(laterWords(it))
  const short = words.length > 80 ? `${words.slice(0, 79).trimEnd()}…` : words
  return `Reminder. ${it.person ? `${it.person.display_name}, ${laterPlace(it)}: ` : ''}${short}`
}

async function tell(words: string, m?: LaterItem['message']) {
  if (!(await iii.ui.toast(words, { action: 'Open' }))) return
  if (m) showAt({ conversation: m.conversation, message: m.id, thread: m.thread })
  else void iii.nav.push('later')
}

/** One after another, for a toast takes the place of the one before it; several that wait are one. */
async function tellAll() {
  if (telling) return
  telling = true
  while (waiting.length > 0 && iii.env.visible) {
    const [first, ...others] = waiting
    waiting = []
    const told = others.length ? tell(`${others.length + 1} reminders are due.`) : tell(wordsOf(first), first.message)
    await Promise.race([told, new Promise((over) => setTimeout(over, OVER))])
  }
  telling = false
}

/** From when the app begins to listen. What is due while nobody looks is told when they are back. */
export function tellReminders() {
  hear((event) => {
    if (event.type !== 'reminded') return
    waiting.push(event.item)
    void tellAll()
  })
  createRoot(() =>
    createEffect(
      on(
        () => iii.env.visible,
        () => void tellAll(),
        { defer: true },
      ),
    ),
  )
}
