import { useState } from 'react'
import {
  type PickerLookId,
  parsePickerLook,
  pickerLookChoice,
  rememberPickerLook,
  unsavedPickerLook,
} from '@/lib/model-picker-look'
import {
  loadPartChoice,
  partEntries,
  storePartChoice,
} from '@/lib/part-entries'
import { useConfigurationChanges } from './use-configuration-changes'

const ENTRY = partEntries.modelPicker

/** The newest save, while it is under way: what the engine had before it is no news. */
let saving: symbol | null = null

/** Shows at once; other browsers follow once the engine has it. */
export async function choosePickerLook(look: PickerLookId): Promise<void> {
  rememberPickerLook(look, { saved: false })
  const own = Symbol(look)
  saving = own
  try {
    await storePartChoice(ENTRY, pickerLookChoice(look))
    if (saving === own) rememberPickerLook(look, { saved: true })
  } finally {
    if (saving === own) saving = null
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

async function sync() {
  // One made here while the engine was away goes to it first.
  const unsaved = saving ? null : unsavedPickerLook()
  if (unsaved) return choosePickerLook(unsaved)
  const theirs = await loadPartChoice(ENTRY)
  if (saving || unsavedPickerLook()) return
  // A look this console doesn't have draws its own, and stays chosen there.
  rememberPickerLook(parsePickerLook(theirs), { saved: true })
}
// An older engine has no such entry: the choice stays this browser's.
const refresh = () => void sync().catch(() => undefined)

/** Once on the page: what was chosen in another browser arrives here. */
export function ModelPickerLookSync() {
  useConfigurationChanges(ENTRY, refresh)
  return null
}
