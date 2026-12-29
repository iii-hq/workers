import { useEffect, useState } from 'react'
import {
  type PickerLookId,
  parsePickerLook,
  pickerLookChoice,
  rememberedPickerLook,
  rememberPickerLook,
} from '@/lib/model-picker-look'
import { subscribeObserved } from '@/lib/observe-events'
import {
  loadPartChoice,
  partEntries,
  storePartChoice,
} from '@/lib/part-entries'

const ENTRY = partEntries.modelPicker

/** Saves under way: what the engine had before them is no news. */
let saving = 0

/** Shows at once; other browsers follow once the engine has it. */
export async function choosePickerLook(look: PickerLookId): Promise<void> {
  rememberPickerLook(look)
  saving += 1
  try {
    await storePartChoice(ENTRY, pickerLookChoice(look))
  } finally {
    saving -= 1
  }
}

/** For the places that offer the choice: whether it reached the engine. */
export function useChoosePickerLook() {
  const [failed, setFailed] = useState(false)
  const choose = (look: PickerLookId) => {
    setFailed(false)
    choosePickerLook(look).catch(() => setFailed(true))
  }
  return { choose, failed }
}

/** Once on the page: what was chosen in another browser arrives here. */
export function ModelPickerLookSync() {
  useEffect(() => {
    let over = false
    let dispose: (() => void) | undefined
    const refresh = async () => {
      const theirs = await loadPartChoice(ENTRY)
      if (over || saving > 0) return
      // A look this console doesn't have draws its own, and stays chosen there.
      if (theirs) return rememberPickerLook(parsePickerLook(theirs))
      // Nobody's choice there: one made here while it was away goes to it.
      const own = rememberedPickerLook()
      if (own) await choosePickerLook(own)
    }
    // An older engine has no such entry: the choice stays this browser's.
    const quietly = () => void refresh().catch(() => undefined)
    quietly()
    void subscribeObserved(
      'configuration::on-updated',
      {
        filters: {
          'input.id': { $in: [ENTRY] },
          'input.event_type': {
            $in: ['configuration:registered', 'configuration:updated'],
          },
        },
      },
      quietly,
    )
      .then((off) => {
        if (over) return off()
        dispose = off
        // What changed before it listened.
        quietly()
      })
      .catch(() => undefined)
    return () => {
      over = true
      dispose?.()
    }
  }, [])
  return null
}
