/**
 * A change of a message that was not saved. The app does not say that somebody is about to go back: they are asked once
 * they went, and are where they were when they want to go on.
 */
import { iii } from '@iii-dev/native-ui'
import type { Message } from './api'

export interface HalfDone {
  /** The field it stood in. */
  key: string
  message: Message
  text: string
}

let left: HalfDone | null = null

/** What the field of a page that was opened again goes on with, once. */
export function takeLeft(key: string): HalfDone | null {
  const now = left?.key === key ? left : null
  if (now) left = null
  return now
}

export const discards = () =>
  iii.ui.confirm({
    title: 'Discard your changes?',
    message: 'The message stays as it was.',
    confirm: 'Discard',
    destructive: true,
  })

export async function askLeft(of: HalfDone, back: () => void): Promise<void> {
  if (await discards()) return
  left = of
  back()
}
