import { type Accessor, createEffect, createMemo, onCleanup } from '@iii-dev/native-ui'
import { SECOND } from '../model/words'

/** Soon at first, for most of it is there in seconds, and then twice a minute as all else that moves slowly. */
const LOOKS = [5, 5, 10, 20].map((s) => s * SECOND)
const SLOW = 30 * SECOND
/**
 * While something is on its way it is read again. `on`: what it is, or
 * whether there is any; another one begins anew, and a reading that says the
 * same doesn't.
 */
export function useSoon(on: Accessor<string | number | boolean | null | undefined>, read: () => void): void {
  const what = createMemo(on)
  createEffect(() => {
    if (what() === null || what() === undefined || what() === false) return
    let next: ReturnType<typeof setTimeout>
    const wait = (i: number) => {
      next = setTimeout(() => {
        read()
        wait(i + 1)
      }, LOOKS[i] ?? SLOW)
    }
    wait(0)
    onCleanup(() => clearTimeout(next))
  })
}
