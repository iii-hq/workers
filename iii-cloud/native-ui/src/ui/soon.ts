import { type Accessor, createEffect, onCleanup } from '@iii-dev/native-ui'
import { SECOND } from '../model/words'

/** While something is on its way it is read again every few seconds: how often a question is asked doesn't change by itself. */
export function useSoon(on: Accessor<unknown>, read: () => void): void {
  createEffect(() => {
    if (!on()) return
    let next: ReturnType<typeof setTimeout>
    const wait = () => {
      next = setTimeout(() => {
        read()
        wait()
      }, 5 * SECOND)
    }
    wait()
    onCleanup(() => clearTimeout(next))
  })
}
