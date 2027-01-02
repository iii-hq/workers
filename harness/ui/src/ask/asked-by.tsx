import type { Host } from '@iii-dev/console-ui'
import type { AskEntry } from '../lib/ask'

/**
 * The sub-agent a permission card is for: the agent's program asks in its own
 * chat, whoever of its agents it was. Nothing when that was the chat's agent.
 */
export function AskedBy({ host, entry, settled }: { host: Host; entry?: AskEntry | null; settled: boolean }) {
  const { name, session_id: sessionId } = entry?.permission?.subagent ?? {}
  if (!name) return null
  const open = host.chat?.openConversation
  return (
    <p className="harness-ui-ask-note harness-ui-ask-by">
      {open && sessionId ? (
        <button
          type="button"
          className="harness-ui-ask-more"
          dir="auto"
          title={name}
          aria-label={`Open chat ${name}`}
          onClick={() => open(sessionId)}
        >
          {name}
        </button>
      ) : (
        <bdi>{name}</bdi>
      )}{' '}
      {settled ? 'asked' : 'asks'}
    </p>
  )
}
