import { useEffect, useRef } from 'react'
import { toastManager } from '@/components/ui/Toast'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  isOwnChange,
  onSwitched,
  type Switch,
  type SwitchChange,
  setSwitch,
  type Where,
} from '@/lib/notification-switch'

const quieter = ({ mode, except }: Switch) =>
  mode === 'off' || (mode === 'on' && except.length > 0)

const NOTHING: Switch = { mode: 'inherit', except: [] }
const idOf = ({ sessionId, projectId }: SwitchChange) =>
  `notifications-switched:${sessionId ? `chat:${sessionId}` : (projectId ?? 'all')}`

/** What stood there, to set it again. */
type Before = Switch & { questions?: boolean }

/**
 * Notifications of a project or of everything went off, or the questions of a
 * chat, and not from this page: the person hears of it on every open console,
 * with a way back to `before`. Nothing that is off keeps this away.
 */
export function switchedToast(
  change: SwitchChange,
  before: Before,
  /** The chat's title. */
  name?: string,
  /** The harness goes by it. Else questions ring, whatever is said here. */
  quietNotices = true,
) {
  const { sessionId, projectId, now, byAgent } = change
  const questions = change.questions && quietNotices
  // Of a chat's other notifications its own line and menu are enough.
  if (sessionId ? !questions : !quieter(now)) return null
  if (isOwnChange(change)) return null
  const off = now.mode === 'off'
  const what = projectId ? 'a project' : 'everything'
  const where: Where = sessionId
    ? { session_id: sessionId }
    : projectId
      ? { project_id: projectId }
      : { all: true }
  const id = idOf(change)
  const title = off
    ? `Notifications for ${what} are ${now.except.length ? 'mostly ' : ''}off`
    : `Some notifications for ${what} are off`
  // An agent can't mean questions, so whatever says so is something else.
  const by =
    byAgent && !questions
      ? 'Set by an agent.'
      : 'Changed in the app or by a program.'
  return {
    id,
    timeout: 0,
    priority: 'high' as const,
    title: sessionId
      ? `Questions and approvals of ${name ? `“${name}”` : 'a chat'} are silent`
      : title,
    // Nobody can say more than that.
    description:
      questions && !sessionId
        ? `Questions and approvals are silent too. ${by}`
        : by,
    actionProps: {
      children: 'Undo',
      onClick: () =>
        void setSwitch(where, before, { questions: before.questions }).then(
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

export function SwitchedToasts({
  name,
}: {
  name?: (sessionId: string) => string | undefined
}) {
  /** What stood there before the first change of those that are up. */
  const before = useRef(new Map<string, Before>())
  const { quietNotices } = useKnownChatCapabilities()
  const latest = useRef({ name, quietNotices })
  useEffect(() => {
    latest.current = { name, quietNotices }
  })
  useEffect(
    () =>
      onSwitched((change) => {
        const id = idOf(change)
        const first = before.current.get(id) ?? change.before ?? NOTHING
        const { sessionId } = change
        const { name, quietNotices } = latest.current
        const title = sessionId ? name?.(sessionId) : undefined
        const toast = switchedToast(change, first, title, quietNotices)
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
