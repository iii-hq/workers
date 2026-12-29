import { Bell, X } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { Button } from '@/components/ui/Button'
import { IconButton } from '@/components/ui/IconButton'
import { Tray } from '@/components/ui/TrayButton'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  coversQuestions,
  type KeptSwitch,
  topicName,
  useChatSwitch,
} from '@/lib/notification-switch'

/** What an agent's switch comes to, in a sentence. */
export function switchedText({ mode, except }: KeptSwitch): string {
  const names = except.map(({ topic }) => topicName(topic)).join(', ')
  if (mode === 'off')
    return names ? `Notifies only about: ${names}` : 'Notifications are off'
  if (mode === 'on')
    return names ? `Notifies, but not about: ${names}` : 'Notifications are on'
  return names
    ? `Notifies in any case about: ${names}`
    : 'Notifications are as everywhere again'
}

const SEEN_KEY = 'iii-notification-switch-seen'

function seenAt(sessionId: string): number {
  try {
    const seen = JSON.parse(localStorage.getItem(SEEN_KEY) ?? '{}')
    return typeof seen?.[sessionId] === 'number' ? seen[sessionId] : 0
  } catch {
    return 0
  }
}

/** The last hundred: a chat has at most one. */
function markSeen(sessionId: string, atMs: number): void {
  try {
    const seen = JSON.parse(localStorage.getItem(SEEN_KEY) ?? '{}')
    const rest = Object.entries(seen).filter(([id]) => id !== sessionId)
    const kept = [...rest.slice(-99), [sessionId, atMs]]
    localStorage.setItem(SEEN_KEY, JSON.stringify(Object.fromEntries(kept)))
  } catch {
    // It shows again after a reload.
  }
}

/**
 * Over the message box: the agent has switched this chat's notifications, and
 * one press takes it back. It stays until the person has said either.
 */
export function AgentSwitched({ sessionId }: { sessionId: string }) {
  const { notifications, quietNotices } = useKnownChatCapabilities()
  const { value, error, set, silenceQuestions } = useChatSwitch(
    sessionId,
    notifications,
  )
  const [closed, setClosed] = useState<{ id: string; atMs: number } | null>(
    null,
  )
  const kept = value?.chat
  // A side chat has its main chat's, and one answer is enough for both.
  const id = value?.id ?? sessionId
  if (!notifications || !kept?.byAgent) return null
  const closedAt = closed?.id === id ? closed.atMs : seenAt(id)
  if (kept.atMs <= closedAt) return null
  return (
    <Tray className="mb-2">
      <div className="flex min-h-9 items-center gap-2 py-1 pr-1.5 pl-3 text-sm">
        <Bell aria-hidden className="size-4 shrink-0 text-ink-faint" />
        <p role="status" className="min-w-0 flex-1 text-ink-faint">
          <span className="text-ink">{switchedText(kept)}</span>{' '}
          <span className="whitespace-nowrap">· set by the agent</span>
          {error ? <span className="block text-alert">{error}</span> : null}
        </p>
        <Button
          size="sm"
          variant="ghost"
          onClick={() =>
            void set(kept.before ?? { mode: 'inherit', except: [] })
          }
        >
          Undo
        </Button>
        <IconButton
          label="Keep it"
          onClick={() => {
            markSeen(id, kept.atMs)
            setClosed({ id, atMs: kept.atMs })
          }}
        >
          <X aria-hidden />
        </IconButton>
      </div>
      {quietNotices && kept.questions !== undefined && coversQuestions(kept) ? (
        <Questions
          key={kept.atMs}
          silent={kept.questions}
          onYes={() => void silenceQuestions()}
        />
      ) : null}
    </Tray>
  )
}

/** Until then a press was meant for what was there before. */
const SETTLED_MS = 700

/**
 * Whether questions are meant too, which an agent can't say for the person. The
 * words are always these, whatever the agent wrote, and it never takes the
 * focus: whoever is typing goes on typing.
 */
function Questions({ silent, onYes }: { silent: boolean; onYes: () => void }) {
  const since = useRef(Number.POSITIVE_INFINITY)
  useEffect(() => {
    since.current = performance.now()
  }, [])
  return (
    <div className="flex min-h-9 items-center gap-2 py-1 pr-1.5 pl-9 text-sm">
      <p className="min-w-0 flex-1 text-ink-faint">
        {silent
          ? 'Questions are silent too'
          : 'Also silence questions and approvals of this chat?'}
      </p>
      {silent ? null : (
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            if (performance.now() - since.current >= SETTLED_MS) onYes()
          }}
        >
          Yes
        </Button>
      )}
    </div>
  )
}
