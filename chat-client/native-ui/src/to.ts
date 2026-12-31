/** Where a row leads. */
import { iii } from '@iii-dev/native-ui'
import { setOpen } from './state'

/** Opens a message in its thread: a list can not be moved to one of its rows. */
export function openTo(to: { conversation: string; message: string; thread?: string | null }): void {
  void iii.nav.push('thread', { conversation: to.conversation, message: to.thread ?? to.message })
}

export function openConversation(id: string): void {
  setOpen(id)
  iii.nav.popToRoot()
}
