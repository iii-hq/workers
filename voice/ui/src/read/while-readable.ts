/** What a person can press to have something read, there while that is possible and only then. */

import type { Host } from '@iii-dev/console-ui'
import { doctor } from '../lib/client'
import type { DoctorResponse } from '../lib/types'

const LOCAL_FN = 'iii::voice-ui::can-read'

/** Reading in the chat is switched on, and there is a voice. */
export function canRead(report: Pick<DoctorResponse, 'tts' | 'chat_controls'>): boolean {
  return report.chat_controls !== false && report.tts.backend !== 'off' && report.tts.available
}

/**
 * Each of `offers` puts something on the page and answers its removal. The
 * answer here takes all away for good. `onChange`: who reads aloud may be another.
 */
export function whileReadable(host: Host, offers: ReadonlyArray<() => () => void>, onChange: () => void = () => {}): () => void {
  let removals: Array<() => void> | null = null
  let asked = 0
  let over = false

  const offer = (possible: boolean) => {
    if (possible === (removals !== null)) return
    for (const remove of removals ?? []) remove()
    removals = possible ? offers.map((put) => put()) : null
  }
  const look = () => {
    const mine = ++asked
    doctor(host.iii)
      .then((report) => { if (!over && mine === asked) offer(canRead(report)) })
      // The worker may only be starting again; a press then says what is wrong.
      .catch(() => {})
  }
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
    window.removeEventListener('focus', look)
    for (const off of offs) off()
    offer(false)
  }
}
