/**
 * Ordered renderer registry for `FunctionCallCard` — replaces the
 * hand-chained `??` dispatch across the first-party FunctionView families,
 * and prepends runtime-injected renderers (injectable UI's
 * `host.functionCalls.register`).
 *
 * Dispatch: injected first (registration order), then first-party, then the
 * JSON fallback in the card itself. First non-null wins; `null` means
 * "fall through".
 */

import { useMemo } from 'react'
import {
  CoderFunctionIdLabel,
  CoderFunctionView,
} from '@/components/chat/coder'
import {
  EngineFunctionIdLabel,
  EngineFunctionView,
  ObserveFunctionView,
} from '@/components/chat/engine'
import { FpFunctionIdLabel, FpFunctionView } from '@/components/chat/fp'
import {
  HarnessFunctionIdLabel,
  HarnessFunctionView,
  HarnessSpawnFunctionView,
} from '@/components/chat/harness'
import {
  RouterFunctionIdLabel,
  RouterFunctionView,
} from '@/components/chat/router'
import {
  StateFunctionIdLabel,
  StateFunctionView,
} from '@/components/chat/state'
import { WebFunctionIdLabel, WebFunctionView } from '@/components/chat/web'
import { normalizeRowSummary } from '@/components/function-call/row-summary'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import { ExtErrorChip, ScopedExtension } from '@/lib/ui-loader'
import { ExtensionScopeProvider } from '@/lib/ui-scope'
import { type RegisteredRenderer, useExtRenderers } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import type {
  FunctionCallRenderer,
  FunctionCallRowSummary,
} from '@/types/injectable-ui'

/**
 * The first-party families (directory, browser, shell, sandbox and
 * workflow moved into their workers' injected UI), in the exact order of
 * the old `??` chains. Each family's `tryRender*` already gates on its own
 * function ids, so an entry returning `null` falls through to the next.
 */
export const FIRST_PARTY_RENDERERS: readonly FunctionCallRenderer[] = [
  // sandbox::* rendering is no longer first-party: the sandbox-code-runner
  // worker ships it as injected UI (sandbox-code-runner/ui/src/sandbox-family).
  {
    id: 'first-party/observe',
    isMatch: ObserveFunctionView.isObserveFunction,
    tryRender: ObserveFunctionView.tryRender,
    tryRenderRunning: ObserveFunctionView.tryRenderRunning,
    tryRenderDisplay: ObserveFunctionView.tryRenderDisplay,
    FunctionIdLabel: HarnessFunctionIdLabel,
  },
  {
    id: 'first-party/engine',
    isMatch: EngineFunctionView.isEngineListFunction,
    tryRender: EngineFunctionView.tryRender,
    tryRenderRunning: EngineFunctionView.tryRenderRunning,
    tryRenderPreview: EngineFunctionView.tryRenderPreview,
    FunctionIdLabel: EngineFunctionIdLabel,
  },
  // directory::* rendering is no longer first-party: the iii-directory
  // worker ships it as injected UI (iii-directory/ui/src/function-call).
  {
    id: 'first-party/web',
    isMatch: WebFunctionView.isWebFunction,
    tryRender: WebFunctionView.tryRender,
    tryRenderRunning: WebFunctionView.tryRenderRunning,
    tryRenderPreview: WebFunctionView.tryRenderPreview,
    FunctionIdLabel: WebFunctionIdLabel,
  },
  {
    id: 'first-party/coder',
    isMatch: CoderFunctionView.isCoderFunction,
    tryRender: CoderFunctionView.tryRender,
    tryRenderRunning: CoderFunctionView.tryRenderRunning,
    tryRenderPreview: CoderFunctionView.tryRenderPreview,
    FunctionIdLabel: CoderFunctionIdLabel,
  },
  // shell::* rendering is no longer first-party: the shell worker ships
  // it as injected UI (ide/ui/src/function-call).
  // workflow::* rendering is no longer first-party: the workflow worker
  // ships it as injected UI (workflow/ui/src/function-call-message).
  {
    id: 'first-party/router',
    isMatch: RouterFunctionView.isRouterFunction,
    tryRender: RouterFunctionView.tryRender,
    tryRenderRunning: RouterFunctionView.tryRenderRunning,
    tryRenderPreview: RouterFunctionView.tryRenderPreview,
    FunctionIdLabel: RouterFunctionIdLabel,
  },
  // `harness::spawn` is the one first-party call with a prominent display:
  // the child it created is a live thing the reader will want to open, so
  // the card stays visible while a phase group collapses (see
  // collapsedTimelineActivities). Registered ahead of the harness family so
  // only spawn gets the treatment.
  {
    id: 'first-party/harness-spawn',
    isMatch: HarnessSpawnFunctionView.isHarnessSpawnFunction,
    tryRender: HarnessSpawnFunctionView.tryRender,
    tryRenderRunning: HarnessSpawnFunctionView.tryRenderRunning,
    tryRenderDisplay: HarnessSpawnFunctionView.tryRenderDisplay,
    FunctionIdLabel: HarnessFunctionIdLabel,
    metadata: { display: true },
  },
  {
    id: 'first-party/harness',
    isMatch: HarnessFunctionView.isHarnessFunction,
    tryRender: HarnessFunctionView.tryRender,
    tryRenderRunning: HarnessFunctionView.tryRenderRunning,
    FunctionIdLabel: HarnessFunctionIdLabel,
  },
  {
    id: 'first-party/fp',
    isMatch: FpFunctionView.isFpFunction,
    tryRender: FpFunctionView.tryRender,
    tryRenderRunning: FpFunctionView.tryRenderRunning,
    tryRenderPreview: FpFunctionView.tryRenderPreview,
    FunctionIdLabel: FpFunctionIdLabel,
  },
  {
    id: 'first-party/state',
    isMatch: StateFunctionView.isStateFunction,
    tryRender: StateFunctionView.tryRender,
    tryRenderRunning: StateFunctionView.tryRenderRunning,
    tryRenderPreview: StateFunctionView.tryRenderPreview,
    FunctionIdLabel: StateFunctionIdLabel,
  },
]

/**
 * What a fenced `redactRaw` returns when the injected implementation throws.
 *
 * Fails CLOSED on purpose: `redactRaw` exists to keep a capability out of the
 * raw pane and off the clipboard, so the usual "degrade to the untouched
 * value" fallback would hand over exactly what it was declared to hide. A
 * broken redactor costs the operator the raw view (the card, the terminal tab
 * and the trace are all still there), never the secret.
 */
export const RAW_REDACTION_FAILED = '[redaction failed — value withheld]'

/** A function's id where nobody draws it in a way of their own. */
export function PlainFunctionId({ functionId }: { functionId: string }) {
  return <span className="text-ink">{functionId}</span>
}

/** A worker's label in the worker's own styles. One that fails leaves the
 *  plain name. */
function fenceLabel({
  renderer,
  scope,
}: RegisteredRenderer): FunctionCallRenderer['FunctionIdLabel'] {
  const Label = renderer.FunctionIdLabel
  if (!Label) return undefined
  return ({ functionId }) => (
    <ExtensionScopeProvider scope={scope}>
      <span data-iii-ui={scope} className="contents">
        <ErrorBoundary
          key={functionId}
          fallback={() => <PlainFunctionId functionId={functionId} />}
        >
          <Label functionId={functionId} />
        </ErrorBoundary>
      </span>
    </ExtensionScopeProvider>
  )
}

/**
 * Fence one injected renderer: a throw inside `tryRender*` (called during
 * the host card's render, outside any boundary) degrades to a chip, and the
 * returned node mounts inside the script's scope wrapper + ErrorBoundary.
 */
function fenceInjected(entry: RegisteredRenderer): FunctionCallRenderer {
  const { renderer, scope, path } = entry
  const matches = (functionId: string): boolean => {
    try {
      return renderer.isMatch(functionId)
    } catch {
      return false
    }
  }
  const wrap = (
    render: (message: FunctionCallMessage) => React.ReactNode | null,
  ) => {
    return (message: FunctionCallMessage): React.ReactNode | null => {
      // A React element is already a non-null dispatch result even when the
      // component later renders null. Gate before calling worker code so a
      // renderer cannot accidentally claim every function and starve the
      // matching injected/first-party renderer behind it.
      if (!matches(message.functionId)) return null
      let node: React.ReactNode | null = null
      try {
        node = render(message)
      } catch (error) {
        console.error(`[iii-ui] renderer ${renderer.id} threw`, error)
        return (
          <ExtErrorChip
            path={path}
            error={error instanceof Error ? error : new Error(String(error))}
          />
        )
      }
      if (node == null) return null
      return (
        <ScopedExtension scope={scope} path={path}>
          {node}
        </ScopedExtension>
      )
    }
  }
  return {
    id: renderer.id,
    isMatch: matches,
    tryRender: wrap((m) => renderer.tryRender(m)),
    tryRenderRunning: renderer.tryRenderRunning
      ? wrap((m) => renderer.tryRenderRunning?.(m) ?? null)
      : undefined,
    tryRenderPreview: renderer.tryRenderPreview
      ? wrap((m) => renderer.tryRenderPreview?.(m) ?? null)
      : undefined,
    tryRenderDisplay: renderer.tryRenderDisplay
      ? wrap((m) => renderer.tryRenderDisplay?.(m) ?? null)
      : undefined,
    FunctionIdLabel: fenceLabel(entry),
    primaryTabLabel: renderer.primaryTabLabel,
    metadata: renderer.metadata,
    redactRaw: renderer.redactRaw
      ? (value: unknown) => {
          try {
            return renderer.redactRaw?.(value)
          } catch (error) {
            console.error(`[iii-ui] redactRaw of ${renderer.id} threw`, error)
            return RAW_REDACTION_FAILED
          }
        }
      : undefined,
    rowSummary: renderer.rowSummary
      ? (message: FunctionCallMessage) => {
          if (!matches(message.functionId)) return null
          try {
            // Read inside the fence: a throwing getter on the value keeps the host's row.
            return normalizeRowSummary(renderer.rowSummary?.(message))
          } catch (error) {
            console.error(`[iii-ui] rowSummary of ${renderer.id} threw`, error)
            return null
          }
        }
      : undefined,
  }
}

/** The dispatch order for a set of injected registrations (fenced first). */
export function functionCallRenderers(
  injected: readonly RegisteredRenderer[],
): readonly FunctionCallRenderer[] {
  return [...injected.map(fenceInjected), ...FIRST_PARTY_RENDERERS]
}

/**
 * The live dispatch order: injected renderers (fenced) first, then the
 * first-party families. Re-computes exactly when a script (re)registers.
 */
export function useFunctionCallRenderers(): readonly FunctionCallRenderer[] {
  const injected = useExtRenderers()
  return useMemo(() => functionCallRenderers(injected), [injected])
}

/**
 * The redactor for one message's raw request/response: every renderer that
 * both declares `redactRaw` and claims `functionId`, one after the other, or
 * `undefined` when none does (the overwhelmingly common case — first-party
 * families never declare it, so the check short-circuits before any `isMatch`
 * call). Once one of them fails, the value stays withheld.
 *
 * The console deliberately knows nothing about what a worker's secrets look
 * like; it only knows that each worker claiming these ids gets to filter what
 * the raw pane shows and what its copy button copies.
 */
export function rawRedactor(
  renderers: readonly FunctionCallRenderer[],
  functionId: string,
): ((value: unknown) => unknown) | undefined {
  const claiming = renderers.filter(
    (renderer) => renderer.redactRaw && renderer.isMatch(functionId),
  )
  if (claiming.length === 0) return undefined
  return (value) =>
    claiming.reduce(
      (left, renderer) =>
        left === RAW_REDACTION_FAILED ? left : renderer.redactRaw?.(left),
      value,
    )
}

/**
 * The collapsed row's words for one message: the first renderer that declares
 * `rowSummary`, claims the function id and returns a usable summary. Null
 * when none does (first-party families never declare it). Called with the
 * message after `redactRaw`, like the args digest.
 */
export function rowSummaryOf(
  renderers: readonly FunctionCallRenderer[],
  message: FunctionCallMessage,
): FunctionCallRowSummary | null {
  for (const renderer of renderers) {
    if (!renderer.rowSummary || !renderer.isMatch(message.functionId)) continue
    const summary = normalizeRowSummary(renderer.rowSummary(message))
    if (summary) return summary
  }
  return null
}

export function firstNonNull(
  renderers: readonly FunctionCallRenderer[],
  pick: (renderer: FunctionCallRenderer) => React.ReactNode | null,
): React.ReactNode | null {
  for (const renderer of renderers) {
    const node = pick(renderer)
    if (node != null) return node
  }
  return null
}

export interface RenderedFunctionCall {
  renderer: FunctionCallRenderer
  node: React.ReactNode
}

/**
 * Resolve both the first non-null node and the renderer that produced it.
 * The owner matters for presentation metadata such as `display`; deriving
 * that hint from a separate `isMatch` pass would let a marker renderer style
 * another renderer's content accidentally.
 */
export function firstRendered(
  renderers: readonly FunctionCallRenderer[],
  pick: (renderer: FunctionCallRenderer) => React.ReactNode | null,
): RenderedFunctionCall | null {
  for (const renderer of renderers) {
    const node = pick(renderer)
    if (node != null) return { renderer, node }
  }
  return null
}
