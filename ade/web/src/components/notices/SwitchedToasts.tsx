import { useEffect, useRef } from 'react'
import { toastManager } from '@/components/ui/Toast'
import {
  isOwnChange,
  onSwitched,
  type Switch,
  type SwitchChange,
  setSwitch,
} from '@/lib/notification-switch'

const quieter = ({ mode, except }: Switch) =>
  mode === 'off' || (mode === 'on' && except.length > 0)

const NOTHING: Switch = { mode: 'inherit', except: [] }
const idOf = ({ projectId }: SwitchChange) =>
  `notifications-switched:${projectId ?? 'all'}`

/**
 * Notifications of a project or of everything went off, and not from this page:
 * the person hears of it on every open console, with a way back to `before`.
 */
export function switchedToast(change: SwitchChange, before: Switch) {
  const { sessionId, projectId, now, byAgent } = change
  if (sessionId || !quieter(now) || isOwnChange(change)) return null
  const off = now.mode === 'off'
  const what = projectId ? 'a project' : 'everything'
  const where = projectId ? { project_id: projectId } : { all: true as const }
  const id = idOf(change)
  return {
    id,
    timeout: 0,
    priority: 'high' as const,
    title: off
      ? `Notifications for ${what} are ${now.except.length ? 'mostly ' : ''}off`
      : `Some notifications for ${what} are off`,
    // Nobody can say more than that.
    description: byAgent
      ? 'Set by an agent.'
      : 'Changed in the app or by a program.',
    actionProps: {
      children: 'Undo',
      onClick: () =>
        void setSwitch(where, before).then(
          () => toastManager.close(id),
          () =>
            toastManager.add({
              title: 'This was not undone',
              description: 'Try again in a moment.',
            }),
        ),
    },
  }
}

export function SwitchedToasts() {
  /** What stood there before the first change of those that are up. */
  const before = useRef(new Map<string, Switch>())
  useEffect(
    () =>
      onSwitched((change) => {
        if (change.sessionId) return
        const id = idOf(change)
        const first = before.current.get(id) ?? change.before ?? NOTHING
        const toast = switchedToast(change, first)
        if (!toast) {
          // On again, here or on another console: what it said is over.
          before.current.delete(id)
          toastManager.close(id)
          return
        }
        before.current.set(id, first)
        toastManager.add({
          ...toast,
          onClose: () => before.current.delete(id),
        })
      }),
    [],
  )
  return null
}
