import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { useAppearance } from '@/lib/appearance-prefs'
import { useConversationsCtx } from '@/lib/conversations-context'
import {
  type AgentChange,
  keepAgentsSettings,
  undoAgentsSetting,
  useAgentsSettings,
} from '@/lib/personal/by-agent'
import {
  type Difference,
  settleDifferences,
  useDifferences,
} from '@/lib/personal/personal-setting'

/**
 * What the person should know about their settings, one note at a time: what an
 * agent changed, then what this browser had when another device's settings took
 * its place. Each is there again after a reload until it is answered. A look by
 * an agent (`AgentLookNotice`) stands in the same place and goes first.
 */
export function PersonalNotices() {
  const changes = useAgentsSettings()
  const differences = useDifferences()
  const [{ agentLook }] = useAppearance()
  const agents = !agentLook && changes.length > 0
  const differ = !agentLook && !agents && differences.length > 0
  return (
    <>
      {/* Always there: a screen reader only hears a place it knows. */}
      <span role="status" className="sr-only">
        {agents ? 'An agent changed your settings.' : null}
        {differ
          ? 'This browser had other settings than your other device.'
          : null}
      </span>
      {agents ? <ByAgent changes={changes} /> : null}
      {differ ? <Differ differences={differences} /> : null}
    </>
  )
}

function Note({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section
      aria-label={label}
      className="fixed inset-x-4 top-30 z-40 mx-auto flex max-w-sm flex-col gap-2 rounded-lg bg-popover px-4 py-3 font-sans text-sm text-popover-foreground shadow-md ring-1 ring-popover-edge"
    >
      {children}
    </section>
  )
}

function ByAgent({ changes }: { changes: readonly AgentChange[] }) {
  const { conversations } = useConversationsCtx()
  const chatOf = ({ sessionId }: AgentChange) =>
    conversations.find(({ id }) => id === sessionId)?.title
  return (
    <Note label="Settings changed by an agent">
      <p>Changed by an agent</p>
      <ul className="flex max-h-48 flex-col gap-2 overflow-y-auto">
        {changes.map((change) => {
          const chat = chatOf(change)
          return (
            <li key={change.id} className="flex items-center gap-2">
              <span className="min-w-0 flex-1 wrap-anywhere">
                {change.name}: {change.now}
                {chat ? (
                  <span className="block text-xs text-muted-foreground">
                    in <bdi>{chat}</bdi>
                  </span>
                ) : null}
              </span>
              <Button
                type="button"
                size="sm"
                variant="secondary"
                aria-label={`Undo ${change.name}`}
                onClick={() => undoAgentsSetting(change.id)}
              >
                Undo
              </Button>
            </li>
          )
        })}
      </ul>
      <Button
        type="button"
        size="sm"
        variant="ghost"
        className="self-start"
        onClick={keepAgentsSettings}
      >
        Keep
      </Button>
    </Note>
  )
}

function Differ({ differences }: { differences: readonly Difference[] }) {
  const [first] = differences
  const alone = differences.length === 1
  return (
    <Note label="Settings of this browser">
      <p>
        {alone
          ? `${first.name}: this browser had ${first.had}, your other device has ${first.now}. Use ${first.had} everywhere?`
          : 'This browser had other settings than your other device. Use them everywhere?'}
      </p>
      {alone ? null : (
        <ul className="flex max-h-48 flex-col gap-1 overflow-y-auto text-muted-foreground">
          {differences.map(({ id, name, had, now }) => (
            <li key={id}>
              {name}: <span className="text-ink">{had}</span>, now {now}
            </li>
          ))}
        </ul>
      )}
      <div className="flex gap-2">
        <Button
          type="button"
          size="sm"
          variant="secondary"
          onClick={() => settleDifferences(true)}
        >
          Use everywhere
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          onClick={() => settleDifferences(false)}
        >
          No
        </Button>
      </div>
    </Note>
  )
}
