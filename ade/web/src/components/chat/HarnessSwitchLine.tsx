import { ArrowLeftRight, ArrowRight } from '@iii-workers/icons'
import { useContext } from 'react'
import {
  BUILT_IN_CATALOG,
  type HarnessEntry,
  harnessEntry,
} from '@/lib/harnesses'
import type { AssistantMessage, Message } from '@/types/chat'
import { HarnessMark } from './HarnessMark'
import { formatModelLabel } from './model-picker-presentation'
import {
  ReplyHarnessContext,
  replyModelName,
  replyProvider,
} from './reply-harness'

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
 * (a harness it lacks reads as its id), each with the model that answered. */
export function HarnessSwitchLine({
  from,
  to,
  replies = {},
}: {
  from: string
  to: string
  replies?: SwitchReplies
}) {
  const catalog = useContext(ReplyHarnessContext)?.catalog ?? BUILT_IN_CATALOG
  const source = { harness: harnessEntry(catalog, from), reply: replies.before }
  const target = { harness: harnessEntry(catalog, to), reply: replies.after }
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
        <span className="inline-flex min-w-0 items-center gap-1.5">
          <ArrowLeftRight className="size-4 shrink-0" />
          <Side {...source} />
        </span>
        <span className="inline-flex min-w-0 items-center gap-1.5">
          <ArrowRight className="size-4 shrink-0" />
          <Side {...target} />
        </span>
      </span>
      <span className="h-px min-w-4 flex-1 bg-edge" aria-hidden="true" />
    </div>
  )
}

interface SideProps {
  harness: HarnessEntry
  reply?: SwitchReplies['before']
}

function modelOf({ harness, reply }: SideProps): string | null {
  // An agent that reported no model has its own id there (`replyRunsLabel`).
  if (!reply?.model || reply.model === harness.id) return null
  if (reply.agent && reply.agent !== harness.id) return null
  const provider = reply.provider ?? replyProvider(reply.model)
  return formatModelLabel(replyModelName(reply.model, provider))
}

function inWords(side: SideProps): string {
  return [side.harness.name, modelOf(side)].filter(Boolean).join(', ')
}

function Side(side: SideProps) {
  const model = modelOf(side)
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5">
      <HarnessMark harness={side.harness} />
      <span className="min-w-0 wrap-anywhere">
        <span className="font-medium text-ink">{side.harness.name}</span>
        {model ? ` · ${model}` : null}
      </span>
    </span>
  )
}
