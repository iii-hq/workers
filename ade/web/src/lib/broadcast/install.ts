import { maskDocument } from './mask'
import { sensitiveFinder } from './sensitive'
import { broadcastWords, isBroadcasting, subscribeBroadcast } from './store'

/** While words are typed the page is read once they rest, not at each key. */
const WORDS_REST_MS = 300

/**
 * Follow the broadcast switch for as long as the page lives. Called before
 * the first render, so a reload while it is on never shows a detail.
 */
export function installBroadcastMode(doc: Document = document): () => void {
  let applied: string | null = null
  let stop: (() => void) | null = null
  let rest: number | undefined
  const apply = () => {
    window.clearTimeout(rest)
    const words = broadcastWords()
    const wanted = isBroadcasting() ? words.join('\n') : null
    if (wanted === applied) return
    applied = wanted
    stop?.()
    stop = wanted === null ? null : maskDocument(doc, sensitiveFinder(words))
    doc.documentElement.toggleAttribute('data-broadcast', wanted !== null)
  }
  apply()
  const unsubscribe = subscribeBroadcast(() => {
    window.clearTimeout(rest)
    // The switch itself never waits.
    if (isBroadcasting() === (applied !== null))
      rest = window.setTimeout(apply, WORDS_REST_MS)
    else apply()
  })
  return () => {
    window.clearTimeout(rest)
    unsubscribe()
    stop?.()
    doc.documentElement.removeAttribute('data-broadcast')
  }
}
