/** How the list is shown on this device. */
import { createSignal, iii } from '@iii-dev/native-ui'
import { type Kept, keptOf, turned } from '../../ui/src/lists'

const KEY = 'list'
const [options, show] = createSignal<Kept>(keptOf(null))
export const listOptions = options

let chosen = false

export function setListOptions(change: Partial<Kept>): void {
  chosen = true
  show({ ...options(), ...change })
  // Without a place to keep it, it holds as long as the app is open.
  void iii.storage.set(KEY, { ...options(), folded: [...options().folded] }).catch(() => {})
}

export const fold = (id: string): void => setListOptions({ folded: turned(options().folded, id) })

/** What was chosen the last time, unless the person was faster. */
export const readListOptions = () =>
  iii.storage.get(KEY).then(
    (kept) => {
      if (!chosen) show(keptOf(kept))
    },
    () => {},
  )
