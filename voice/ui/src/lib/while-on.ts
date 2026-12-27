/** What Voice puts on the console's screens: there while its part is switched on and possible, and only then. */

import type { Host } from '@iii-dev/console-ui'
import { doctor } from './client'
import type { DoctorResponse } from './types'

const LOCAL_FN = 'iii::voice-ui::what-is-on'

/** The part of the worker's answer that decides. */
export type Standing = Pick<DoctorResponse, 'stt' | 'tts' | 'parts' | 'chat_controls'>

/** Somebody listens, and dictation is switched on. */
export const canDictate = ({ parts, stt }: Pick<Standing, 'stt' | 'parts'>): boolean =>
  parts?.dictation !== false && stt.backend !== 'off'

/** Something can be heard: reading aloud is switched on, or voice chat. What it still lacks, a press says. */
export const maySpeak = ({ parts, tts }: Pick<Standing, 'tts' | 'parts'>): boolean =>
  (parts?.read_aloud !== false || parts.voice_chat !== false) && tts.backend !== 'off'

/** Reading aloud is switched on, somebody reads, and nothing is lacking. */
export const canRead = ({ parts, tts }: Pick<Standing, 'tts' | 'parts'>): boolean =>
  parts?.read_aloud !== false && tts.backend !== 'off' && tts.available

export interface Offer {
  /** Something else than before puts it anew; `false` takes it away. */
  when: (report: Standing) => string | boolean
  /** Puts it on the screen and answers its removal: `leaving` when the page goes, else its part is off. */
  put: () => (leaving: boolean) => void
  /** There already while the worker has not said yet what is on. */
  meanwhile?: boolean
}

const AGAIN_MS = 2_000

const OFF = 'iii-voice-dictation-off'
/**
 * Whether dictation was off when this browser asked last. Only then the
 * console's own mic is kept away before the worker answers: while Voice is being
 * installed, the console waits for the real one.
 */
export function dictationWasOff(): boolean {
  try { return localStorage.getItem(OFF) !== null } catch { return false }
}
export function rememberDictation(on: boolean): void {
  try {
    if (on) localStorage.removeItem(OFF)
    else localStorage.setItem(OFF, '1')
  } catch { /* A private window: it is asked again. */ }
}

/** The answer takes all away for good. `onChange`: who listens or reads may be another; `onReport`: what the worker says of it now. */
export function whileOn(host: Host, offers: readonly Offer[], onChange: () => void = () => {}, onReport: (now: Standing) => void = () => {}): () => void {
  const there: Array<{ as: string | true; remove: (leaving: boolean) => void } | null> = offers.map(() => null)
  let asked = 0
  let over = false
  let answered = false
  let again: ReturnType<typeof setTimeout> | undefined

  const offer = (wanted: (offer: Offer) => string | boolean) => {
    const next = offers.map(wanted)
    const same = (index: number) => next[index] === (there[index]?.as ?? false)
    // What goes goes first: two can have one place.
    offers.forEach((_, index) => {
      if (same(index)) return
      there[index]?.remove(over)
      there[index] = null
    })
    offers.forEach(({ put }, index) => {
      const as = next[index]
      if (as !== false && !same(index)) there[index] = { as, remove: put() }
    })
  }
  const look = () => {
    const mine = ++asked
    clearTimeout(again)
    doctor(host.iii).then((report) => {
      if (over || mine !== asked) return
      answered = true
      onReport(report)
      offer(({ when }) => when(report))
    }, () => {
      // The worker may only be starting: what is there stays, and a press says what is wrong.
      if (!over && !answered && mine === asked) again = setTimeout(look, AGAIN_MS)
    })
  }
  offer(({ meanwhile }) => meanwhile ?? false)
  look()
  const local = `${LOCAL_FN}::${Math.random().toString(36).slice(2)}`
  const offs = [host.iii.on(local, () => {
    onChange()
    look()
  })]
  try {
    offs.push(host.iii.observe('voice::on-choice', `${local}::${host.iii.browserId}`))
  } catch {
    // A worker without the event: it is looked at when the window comes back.
  }
  window.addEventListener('focus', look)
  return () => {
    over = true
    clearTimeout(again)
    window.removeEventListener('focus', look)
    for (const off of offs) off()
    offer(() => false)
  }
}
