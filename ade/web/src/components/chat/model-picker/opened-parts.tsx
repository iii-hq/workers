/**
 * The parts of the open picker, for the button that opens it. They are a file
 * of their own (`opened.ts`), so that a console nobody has picked a model in
 * yet does not load them. Pointing at the button or focusing it fetches them;
 * the popup opens once they are there.
 */
import { type ComponentType, useEffect, useSyncExternalStore } from 'react'

type Parts = typeof import('./opened')

let parts: Parts | null = null
let hasFailed = false
let loading: Promise<void> | null = null
const listeners = new Set<() => void>()

function settle(next: Parts | null) {
  parts = next
  hasFailed = next === null
  loading = null
  for (const listener of [...listeners]) listener()
}

/** Asked again after it failed, it tries again. */
export function loadOpenedParts(): Promise<void> {
  if (parts) return Promise.resolve()
  loading ??= import('./opened').then(settle, () => settle(null))
  return loading
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

const useParts = () =>
  useSyncExternalStore(
    subscribe,
    () => parts ?? (hasFailed ? 'failed' : null),
    () => null,
  )

/** Whether there is something to show; asks for it while `wanted`. */
export function useOpenedParts(wanted: boolean): boolean {
  const state = useParts()
  useEffect(() => {
    if (wanted) void loadOpenedParts()
  }, [wanted])
  return state !== null
}

function part<Props extends object>(
  pick: (loaded: Parts) => ComponentType<Props>,
  Fallback: ComponentType = () => null,
) {
  return function OpenedPart(props: Props) {
    const state = useParts()
    if (state === null || state === 'failed') return <Fallback />
    const Part = pick(state)
    return <Part {...props} />
  }
}

function NotLoaded() {
  return (
    <p role="alert" className="p-4 text-sm text-alert">
      The models didn’t load. Close this and open it again.
    </p>
  )
}

export const DockedModelPicker = part(
  (loaded) => loaded.DockedModelPicker,
  NotLoaded,
)
export const ModelDetailsRow = part((loaded) => loaded.ModelDetailsRow)
export const ComposerEffortColumn = part(
  (loaded) => loaded.ComposerEffortColumn,
)
export const ComposerPickerFooter = part(
  (loaded) => loaded.ComposerPickerFooter,
)
export const PickerNote = part((loaded) => loaded.PickerNote)
