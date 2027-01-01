/**
 * The sandbox-code-runner function-call renderers — one module per
 * rendered op:
 *
 *   sandbox-code-runner::run               → ./run
 *   sandbox-code-runner::register_function → ./register-function
 *   sandbox-code-runner::teardown          → ./teardown
 *
 * Registered through `host.functionCalls`, so they dispatch BEFORE the
 * console's first-party families and override how those calls render in chat
 * and in the traces span tab.
 *
 * The console calls a registered renderer only when `isMatch` claims the
 * function id. Each `tryRender*` can still return null for an unsupported
 * payload or state to fall through.
 *
 * Unlike node-engine's, these cards do NOT fall through on error outputs:
 * sandbox-code-runner's error messages quote the `runtime_id` by design
 * (`unknown runtime_id {id}`, `runtime {id} expired: …` — error.rs), and a
 * runtime id is a capability, so the console's default error view would print
 * it verbatim. Each card renders its own `ErrorCard` with the message routed
 * through `redactRuntimeIds`.
 *
 * `sandbox-code-runner::inject-guidance` is deliberately NOT rendered: it is
 * a harness-internal `pre_generate` hook (see
 * src/functions/inject_guidance.rs) that appends usage guidance to an
 * agent's system prompt, not a call anyone makes on purpose. It keeps the
 * console's default card.
 */

import type { FunctionCallRenderer, Host } from '@iii-dev/console-ui'
import { redactRuntimeIdsDeep } from '../lib/shared'
import { createListRuntimesRenderer } from './list-runtimes'
import { createRegisterFunctionRenderer } from './register-function'
import { createRunRenderer } from './run'
import { createTeardownRenderer } from './teardown'
import { runnerRowSummary } from './words'

/**
 * `redactRaw` is attached here rather than card by card: the console's
 * function-call card mounts a `raw json` tab (and a copy button) that
 * renders `input`/`output` verbatim whatever the card does, and EVERY
 * sandbox-code-runner payload can carry a `runtime_id` — in a field, in a
 * line of program output, in one of the error messages that quote it by
 * design (error.rs). It is a property of the worker's payloads, not of any
 * one op, so a renderer cannot opt out by omission.
 */
export function createSandboxCodeRunnerRenderers(
  host: Host,
): FunctionCallRenderer[] {
  return [
    createRunRenderer(host),
    createRegisterFunctionRenderer(host),
    createTeardownRenderer(host),
    createListRuntimesRenderer(host),
  ].map((renderer) => ({
    ...renderer,
    redactRaw: redactRuntimeIdsDeep,
    rowSummary: runnerRowSummary,
  }))
}
