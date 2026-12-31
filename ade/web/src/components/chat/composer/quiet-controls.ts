import {
  createContext,
  useCallback,
  useContext,
  useLayoutEffect,
  useMemo,
  useState,
} from 'react'
import { isInBar, useMessageBar } from '@/lib/message-bar'
import type { ComposerControlRegistration } from '@/types/injectable-ui'

/** A worker's control that the person took out of the box, by its `label`. */
export interface QuietControl {
  id: string
  label: string
}

interface MountedControl {
  label: string
  /** Undefined for one that never says whether it differs from its default. */
  atDefault?: boolean
}

interface QuietControls {
  /** The controls the menu lists instead of the toolbar. */
  list: readonly QuietControl[]
  /** A control is there; what it has reported so far stays. */
  mount: (id: string, label: string) => void
  report: (id: string, control: MountedControl | null) => void
  /** The person chose or used it: it stays in the toolbar of this chat. */
  keep: (id: string) => void
}

/** Provided by a composer whose menu can list them; without it all stay in view. */
export const QuietControlsContext = createContext<QuietControls | null>(null)

const NONE: ReadonlySet<string> = new Set()

export function useQuietControls(chatId: string): QuietControls {
  const bar = useMessageBar()
  const [mounted, setMounted] = useState<ReadonlyMap<string, MountedControl>>(
    new Map(),
  )
  const [kept, setKept] = useState({ chatId, ids: NONE })
  const ids = kept.chatId === chatId ? kept.ids : NONE
  const report = useCallback((id: string, control: MountedControl | null) => {
    setMounted((current) => {
      const before = current.get(id)
      if (
        before?.label === control?.label &&
        before?.atDefault === control?.atDefault
      )
        return current
      const next = new Map(current)
      if (control) next.set(id, control)
      else next.delete(id)
      return next
    })
  }, [])
  const mount = useCallback((id: string, label: string) => {
    setMounted((current) =>
      current.has(id) ? current : new Map(current).set(id, { label }),
    )
  }, [])
  const keep = useCallback(
    (id: string) =>
      setKept((current) => {
        const before = current.chatId === chatId ? current.ids : NONE
        return before.has(id)
          ? current
          : { chatId, ids: new Set([...before, id]) }
      }),
    [chatId],
  )
  return useMemo(
    () => ({
      list: [...mounted].flatMap(([id, { label, atDefault }]) =>
        isInBar(bar, id) || atDefault === false || ids.has(id)
          ? []
          : [{ id, label }],
      ),
      mount,
      report,
      keep,
    }),
    [mounted, bar, ids, mount, report, keep],
  )
}

/** One control's place in the toolbar; null where every control stays in view. */
export function useQuietControl({
  id,
  label = id,
  render,
}: Pick<ComposerControlRegistration, 'id' | 'label' | 'render'>) {
  const quiet = useContext(QuietControlsContext)
  const report = quiet?.report
  const mount = quiet?.mount
  const reportAtDefault = useMemo(
    () => report && ((atDefault: boolean) => report(id, { label, atDefault })),
    [report, id, label],
  )
  // What another version of the control said doesn't count for this one.
  // biome-ignore lint/correctness/useExhaustiveDependencies: render says which control it is
  useLayoutEffect(() => {
    // One that says it itself has done so by now: its effect runs first.
    mount?.(id, label)
    return () => report?.(id, null)
  }, [mount, report, id, label, render])
  if (!quiet) return null
  return {
    reportAtDefault,
    hidden: quiet.list.some((control) => control.id === id),
    keep: () => quiet.keep(id),
  }
}

/** Shows what the menu's row stands for: its own menu, or the focus on it. */
export function openQuietControl(within: HTMLElement | null, id: string) {
  const trigger = within?.querySelector<HTMLElement>(
    `[data-composer-control="${CSS.escape(id)}"] :is(button, input, select, a[href])`,
  )
  trigger?.focus()
  // Only what opens something: a press on anything else could change it.
  if (trigger?.matches('[aria-haspopup]')) trigger.click()
}
