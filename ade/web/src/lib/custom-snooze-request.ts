/**
 * Asks for a wake time of the person's own, from a row, the palette or a
 * group. One host draws the dialog, the most recently mounted one, as with the
 * account dialog.
 */
export interface CustomSnooze {
  /** The moment (epoch ms). */
  until: number
  /** Sent off with the keyboard, which needs a place to go on from. */
  keyboard: boolean
}

type Answer = (custom: CustomSnooze | null) => void
type Host = (answer: Answer) => void

const hosts: Host[] = []

/** What was chosen, or `null` when it was called off. */
export function requestCustomSnooze(): Promise<CustomSnooze | null> {
  const host = hosts.at(-1)
  if (!host) return Promise.resolve(null)
  return new Promise((resolve) => host(resolve))
}

export function onCustomSnoozeRequest(host: Host): () => void {
  hosts.push(host)
  return () => {
    const index = hosts.lastIndexOf(host)
    if (index !== -1) hosts.splice(index, 1)
  }
}
