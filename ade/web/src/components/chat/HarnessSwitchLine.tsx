import { ArrowLeftRight } from '@iii-workers/icons'
import { lazy, Suspense, useContext } from 'react'
import {
  BUILT_IN_CATALOG,
  type HarnessEntry,
  harnessEntry,
} from '@/lib/harnesses'
import type { HandoverAgent, HarnessSwitchEntry } from '@/lib/sessions/handover'
import type { AssistantMessage, Message } from '@/types/chat'
import { HandoffEndpoints } from './HandoffEndpoints'
import { formatModelLabel } from './model-picker-presentation'
import {
  ReplyHarnessContext,
  replyModelName,
  replyProvider,
} from './reply-harness'

const HandoffRow = lazy(() =>
  import('./HandoffRow').then(({ HandoffRow }) => ({ default: HandoffRow })),
)

/** The last reply before a harness switch and the first one after it. */
export interface SwitchReplies {
  before?: Pick<AssistantMessage, 'agent' | 'model' | 'provider'>
  after?: Pick<AssistantMessage, 'agent' | 'model' | 'provider'>
}

/** The replies next to the switch `id`: none from beyond another switch, which
 * another harness wrote. */
export function repliesAroundSwitch(
  messages: readonly Message[],
  id: string,
): SwitchReplies {
  const at = messages.findIndex((message) => message.id === id)
  if (at < 0) return {}
  const reply = (from: number, step: 1 | -1) => {
    for (let i = from; i >= 0 && i < messages.length; i += step) {
      const message = messages[i]
      if (message.role === 'system' && message.kind === 'harness-switch') break
      if (message.role === 'assistant' && message.model) return message
    }
    return undefined
  }
  return { before: reply(at - 1, -1), after: reply(at + 1, 1) }
}

/** Where a conversation moved to another harness, named from the catalogue
 * with the model that answered on each side. */
export function HarnessSwitchLine({
  from,
  to,
  handover,
  replies = {},
  sentence = '',
  sessionId,
}: HarnessSwitchEntry & {
  replies?: SwitchReplies
  sentence?: string
  sessionId?: string
}) {
  const catalog = useContext(ReplyHarnessContext)?.catalog ?? BUILT_IN_CATALOG
  const source = { harness: harnessEntry(catalog, from), reply: replies.before }
  const target = { harness: harnessEntry(catalog, to), reply: replies.after }
  if (handover) {
    return (
      <Suspense fallback={sentence}>
        <HandoffRow
          from={from}
          to={to}
          sentence={sentence}
          sessionId={sessionId}
          handover={{
            ...handover,
            oldAgent: withModel(handover.oldAgent, source),
            newAgent: handover.moved
              ? withModel(handover.newAgent, target)
              : handover.newAgent,
          }}
        />
      </Suspense>
    )
  }
  return (
    // biome-ignore lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: a static, non-focusable separator that carries its label text, which an <hr> cannot hold
    <div
      // biome-ignore lint/a11y/useAriaPropsForRole: aria-valuenow is required of a focusable separator only
      role="separator"
      aria-label={`Switched from ${inWords(source)} to ${inWords(target)}`}
      data-harness-switch=""
      className="my-2 flex items-center gap-3"
    >
      <span className="h-px min-w-4 flex-1 bg-edge" aria-hidden="true" />
      <span
        aria-hidden="true"
        className="flex min-w-0 flex-wrap items-center justify-center gap-x-1.5 gap-y-1 text-xs text-ink-faint"
      >
        <ArrowLeftRight className="size-4 shrink-0" />
        <HandoffEndpoints
          source={source.harness}
          target={target.harness}
          oldAgent={{ model: modelOf(source) }}
          newAgent={{ model: modelOf(target) }}
        />
      </span>
      <span className="h-px min-w-4 flex-1 bg-edge" aria-hidden="true" />
    </div>
  )
}

interface SideProps {
  harness: HarnessEntry
  reply?: SwitchReplies['before']
}

function modelOf({ harness, reply }: SideProps): string | undefined {
  // An agent that reported no model has its own id there (`replyRunsLabel`).
  if (!reply?.model || reply.model === harness.id) return undefined
  if (reply.agent && reply.agent !== harness.id) return undefined
  const provider = reply.provider ?? replyProvider(reply.model)
  return formatModelLabel(replyModelName(reply.model, provider))
}

function inWords(side: SideProps): string {
  return [side.harness.name, modelOf(side)].filter(Boolean).join(', ')
}

/** A recorded model takes precedence over the neighbouring reply. */
function withModel(agent: HandoverAgent, side: SideProps): HandoverAgent {
  return agent.model || agent.modelId
    ? agent
    : { ...agent, model: modelOf(side) }
}
