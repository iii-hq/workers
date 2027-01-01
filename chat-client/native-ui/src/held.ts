/** What agents wrote for the person to send, in one conversation or in one thread. */
import { createSignal, onCleanup } from '@iii-dev/native-ui'
import { lastWins } from '../../ui/src/reads'
import type { Held, Message } from './api'
import { act, call, hear } from './api'

export function useHeld(conversation: string, thread: string | null, onSent: (message: string) => void) {
  const [held, setHeld] = createSignal<readonly Held[]>([])
  const look = lastWins(() => call<{ held: Held[] }>('held::list', { conversation, ...(thread ? { thread } : {}) }))
  /** The field is there without it. */
  const read = () =>
    look().then(
      (all) => all && setHeld(all.held),
      () => {},
    )
  void read()
  onCleanup(
    hear((event) => {
      const isHere = event.type === 'held' && event.conversation === conversation && event.thread === thread
      if (isHere || (event.type === 'reload' && ['*', conversation].includes(event.conversation))) void read()
    }),
  )
  const without = (one: Held) => setHeld((all) => all.filter((h) => h.id !== one.id))
  return {
    held,
    send: (one: Held) =>
      act(async () => {
        const { message } = await call<{ message: Message | null }>('held::send', { id: one.id })
        without(one)
        if (message) onSent(message.id)
      }, `held ${one.id}`),
    /** `before`: what is done first, for the answer may be lost. True: it is gone from here. */
    drop: (one: Held, before = () => {}) =>
      act(async () => {
        before()
        await call('held::drop', { id: one.id })
        without(one)
      }, `held ${one.id}`),
  }
}
