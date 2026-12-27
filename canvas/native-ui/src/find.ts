/** Words looked for on the screens, asked once the person stops typing. */

import { type Accessor, createEffect, createSignal, iii, onCleanup } from '@iii-dev/native-ui'
import { type Found, readFound } from './model/api'
import { count, canvases as many, screens, why } from './model/words'
import { FN, read } from './store'

const PAUSE = 250
/** What was found for the words before stays this long, so that nothing blinks; after that it would answer for the new ones. */
const STAYS = 1_000
/** Letters the worker takes. */
export const MOST_LETTERS = 200

export interface Finding {
  /** What was found for `asked`; it stays a moment while the next words are looked for. Null: nothing was asked, or it isn't known. */
  found: Accessor<Found | null>
  asked: Accessor<string>
  busy: Accessor<boolean>
  error: Accessor<string>
}

export function useFind(text: Accessor<string>, canvas?: string): Finding {
  const [answer, setAnswer] = createSignal<{ text: string; found: Found } | null>(null)
  const [busy, setBusy] = createSignal(false)
  const [error, setError] = createSignal('')
  let generation = 0
  createEffect(() => {
    const words = text().trim().slice(0, MOST_LETTERS)
    const mine = ++generation
    if (!words || !iii.env.online) {
      setBusy(false)
      if (!words) setAnswer(null)
      return
    }
    setBusy(true)
    const old = setTimeout(() => mine === generation && setAnswer(null), PAUSE + STAYS)
    const timer = setTimeout(async () => {
      try {
        const found = readFound(await read(FN.find, { text: words, ...(canvas ? { canvas_id: canvas } : {}) }))
        if (mine !== generation) return
        setAnswer({ text: words, found })
        setError('')
      } catch (e) {
        if (mine === generation) {
          setAnswer(null)
          setError(why(e))
        }
      }
      clearTimeout(old)
      if (mine === generation) setBusy(false)
    }, PAUSE)
    onCleanup(() => {
      clearTimeout(timer)
      clearTimeout(old)
    })
  })
  onCleanup(() => generation++)
  return { found: () => answer()?.found ?? null, asked: () => answer()?.text ?? '', busy, error }
}

/** `4 screens in 3 canvases`. */
export function foundLine(found: Found): string {
  if (!found.canvases.length) return 'No screen has these words'
  const n = found.more ? `More than ${count(found.count, 'screen')}` : screens(found.count)
  return `${n} in ${many(found.canvases.length)}`
}
