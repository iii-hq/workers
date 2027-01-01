/** Buttons whose press goes to another thing once what is shown changed. */

import { createEffect, createSignal, on, onCleanup } from '@iii-dev/native-ui'

/** The second click of a double one comes by then. As long as a card of the app's own waits once it changed. */
export const AGAIN_BY = 700

/** Whether `shown` changed just now: another thing is under the pointer, and no press is for it until a double click is over. */
export function justChanged(shown: () => string): () => boolean {
  const [rests, setRests] = createSignal(false)
  let rested: ReturnType<typeof setTimeout> | undefined
  createEffect(
    on(
      shown,
      () => {
        setRests(true)
        clearTimeout(rested)
        rested = setTimeout(() => setRests(false), AGAIN_BY)
      },
      { defer: true },
    ),
  )
  onCleanup(() => clearTimeout(rested))
  return rests
}
