import type { ReactNode } from 'react'
import { useFunctionCallRenderers } from '@/components/function-call/renderer-registry'
import { withoutSecrets } from '@/lib/without-secrets'
import type { FunctionCallMessage } from '@/types/chat'
import { AgentRunCard } from './AgentRunCard'
import { AttemptContext } from './attempt-context'
import { CallFold, type CallFoldProps } from './CallFold'
import type { CallRunKind } from './call-runs'
import { baseName, callWords } from './call-words'
import { callFailed } from './FunctionCallCard'
import { ObserveRunCard } from './ObserveRunCard'

type FoldState = Pick<CallFoldProps, 'defaultOpen' | 'forceOpen' | 'onOpen'>

/** Neighbouring calls of one kind, as the row that stands for them all. */
export function CallRunCard({
  kind,
  calls,
  children,
  ...fold
}: FoldState & {
  kind: CallRunKind
  calls: readonly FunctionCallMessage[]
  /** One row per call, in the calls' order. */
  children: readonly ReactNode[]
}) {
  switch (kind) {
    case 'observes':
      return (
        <ObserveRunCard {...fold} calls={calls}>
          {children}
        </ObserveRunCard>
      )
    case 'agents':
      return (
        <AgentRunCard {...fold} calls={calls}>
          {children}
        </AgentRunCard>
      )
    case 'attempts':
      return (
        <AttemptsCard {...fold} calls={calls}>
          {children}
        </AttemptsCard>
      )
    case 'reads':
      return (
        <ReadsCard {...fold} calls={calls}>
          {children}
        </ReadsCard>
      )
  }
}

/** The same thing tried again and again: what matters is how it ended. */
function AttemptsCard({
  calls,
  children,
  ...fold
}: FoldState & {
  calls: readonly FunctionCallMessage[]
  children: readonly ReactNode[]
}) {
  const renderers = useFunctionCallRenderers()
  const last = calls[calls.length - 1]
  const running = !!last.running
  const pending = !!last.pendingApproval
  const failed = callFailed(renderers, last)
  const words = callWords(last.functionId, last.input, last.output, running)
  const title = withoutSecrets(
    last.description?.trim() ||
      (words.title
        ? [words.title, words.object].filter(Boolean).join(' ')
        : last.functionId),
  )
  const ending = pending
    ? 'waiting for your approval'
    : running
      ? 'trying again'
      : failed
        ? 'none worked'
        : 'the last worked'
  const line = `${calls.length} attempts · ${ending}`
  return (
    <CallFold
      {...fold}
      kind="attempts"
      count={calls.length}
      status={
        pending ? 'pending' : running ? 'running' : failed ? 'error' : 'done'
      }
      glyph={words.glyph}
      // The attempts before it did not work, so this one is said to have.
      passed={!failed}
      title={title}
      line={line}
      lineTone={failed ? 'alert' : undefined}
      label={`${title}: ${line} · show each attempt`}
    >
      {children.map((child, index) => (
        <AttemptContext key={calls[index].id} value={index + 1}>
          {child}
        </AttemptContext>
      ))}
    </CallFold>
  )
}

/** Files read one after the other. */
function ReadsCard({
  calls,
  children,
  ...fold
}: FoldState & {
  calls: readonly FunctionCallMessage[]
  children: readonly ReactNode[]
}) {
  const paths = [
    ...new Set(
      calls.flatMap(
        (call) =>
          callWords(call.functionId, call.input, undefined).objectTitle?.split(
            '\n',
          ) ?? [],
      ),
    ),
  ]
  const title = `Read ${paths.length} ${paths.length === 1 ? 'file' : 'files'}`
  const names = paths.map(baseName).join(' · ')
  return (
    <CallFold
      {...fold}
      kind="reads"
      count={calls.length}
      status="done"
      glyph="read"
      title={title}
      detail={names}
      label={`${title}: ${names} · show each one`}
    >
      {children}
    </CallFold>
  )
}
