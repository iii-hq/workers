import { createContext, use, useSyncExternalStore } from 'react'
import { LOOKS } from '@/components/chat/model-picker/looks'
import type { OfferedLook } from '@/components/chat/model-picker/looks/look'
import { useMediaQuery } from '@/hooks/use-media-query'

/**
 * Which look draws the model picker. The choice is the person's and lives in
 * the engine's `configuration` (`hooks/use-model-picker-look.ts`); the copy
 * here is what the next picker opens with, in the frame of the click.
 */
export type PickerLookId = string

const COPY_KEY = 'iii-model-picker-look'
/** There while the engine has not taken the copy yet. */
const UNSAVED_KEY = 'iii-model-picker-look-unsaved'

/** As the entry has it: the console's own looks are `ade:NAME`. */
export const pickerLookChoice = (look: PickerLookId) => `ade:${look}`

/** One of the console's own; anything else, a worker's too, is no choice. */
export const parsePickerLook = (value: unknown): PickerLookId | null =>
  LOOKS.find(({ id }) => pickerLookChoice(id) === value)?.id ?? null

const defaultLook = () => LOOKS[0]?.id ?? ''

const listeners = new Set<() => void>()
/** Undefined until it is read; null while the person chose none. */
let chosen: PickerLookId | null | undefined
let unsaved: boolean | undefined

/** What this browser last heard was chosen; null for nothing. */
export function rememberedPickerLook(): PickerLookId | null {
  if (chosen === undefined) {
    try {
      chosen = parsePickerLook(localStorage.getItem(COPY_KEY))
    } catch {
      chosen = null
    }
  }
  return chosen
}

/** What was chosen here and the engine doesn't have yet. */
export function unsavedPickerLook(): PickerLookId | null {
  if (unsaved === undefined) {
    try {
      unsaved = localStorage.getItem(UNSAVED_KEY) !== null
    } catch {
      unsaved = false
    }
  }
  return unsaved ? rememberedPickerLook() : null
}

const read = () => rememberedPickerLook() ?? defaultLook()

/** Null goes back to the default, also to a later one. */
export function rememberPickerLook(
  look: PickerLookId | null,
  { saved }: { saved: boolean },
): void {
  chosen = look
  unsaved = !saved
  try {
    if (look) localStorage.setItem(COPY_KEY, pickerLookChoice(look))
    else localStorage.removeItem(COPY_KEY)
    if (saved) localStorage.removeItem(UNSAVED_KEY)
    else localStorage.setItem(UNSAVED_KEY, '1')
  } catch {
    // Without storage it holds until the page is closed.
  }
  for (const listener of [...listeners]) listener()
}

function subscribe(listener: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key !== COPY_KEY && event.key !== null) return
    chosen = undefined
    unsaved = undefined
    listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

/** One look whatever is chosen: for a preview, a story or a test. */
export const PickerLookContext = createContext<PickerLookId | null>(null)

export function usePickerLook(): PickerLookId {
  const one = use(PickerLookContext)
  const look = useSyncExternalStore(subscribe, read, defaultLook)
  return one ?? look
}

/** As far as the console's sheets go (`BottomSheet`). */
const PHONE_QUERY = '(max-width: 767px)'

/** The chosen look itself, for whoever draws a part of the picker. */
export function useChosenLook(): OfferedLook {
  const isPhone = useMediaQuery(PHONE_QUERY)
  const chosen = usePickerLook()
  const look = LOOKS.find(({ id }) => id === chosen) ?? LOOKS[0]
  if (!look) throw new Error('the model picker has no look')
  return isPhone && look.look.phone
    ? { ...look, look: { ...look.look, ...look.look.phone } }
    : look
}
