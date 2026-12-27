/**
 * Zod schemas + helpers for the harness function family.
 *
 * Wire sources:
 *   workers/harness/src/functions/spawn.rs  -> SpawnRequest / SpawnOptions
 *                                              SpawnResponse (direct call)
 *   workers/harness/src/deferred.rs         -> resolve_parent (pending result:
 *                                              { content, details } envelope)
 *   workers/harness/tests/golden/schemas/harness.spawn.json
 *
 * Schemas are non-strict so additive wire fields don't break the UI, and
 * optionals are `.nullish()` — serde skips `None` but model-emitted JSON may
 * carry explicit nulls. `task` is required on the wire but optional here: a
 * gated call's preview input can be a clipped `arguments_excerpt`.
 */
import { z } from 'zod'
import { unwrapEnvelope } from '@/components/chat/sandbox/parsers'
import { AGENT_CALL, isAgentCall } from '@/lib/sessions/stored-records'

export { unwrapEnvelope }

/* Synthetic + namespaced harness functions. `submit_result` is the
   output-contract fallback the harness injects into a turn;
   `harness::spawn` is the sub-agent pending call. */
export const HARNESS_FUNCTION_IDS = ['submit_result', 'harness::spawn'] as const
export type HarnessFunctionId = (typeof HARNESS_FUNCTION_IDS)[number]

const HARNESS_FUNCTION_ID_SET: ReadonlySet<string> = new Set<string>(
  HARNESS_FUNCTION_IDS,
)

export function isHarnessFunction(id: string): id is HarnessFunctionId {
  return HARNESS_FUNCTION_ID_SET.has(id)
}

/* ---------------- request ---------------- */

export const spawnModeSchema = z.enum(['ask', 'agent'])
export type SpawnMode = z.infer<typeof spawnModeSchema>

export const thinkingLevelSchema = z.enum([
  'off',
  'minimal',
  'low',
  'medium',
  'high',
  'xhigh',
])

export const systemPromptStrategySchema = z.enum(['override', 'enrich'])

export const outputContractSchema = z.union([
  z.object({ type: z.literal('text') }),
  z.object({ type: z.literal('json'), schema: z.unknown().optional() }),
])
export type OutputContract = z.infer<typeof outputContractSchema>

/** How allowed functions reach the model. Spawns recorded before 0.26 name
 * the `agent_call` mode `agent_trigger`. */
const exposeModeSchema = z.preprocess(
  (value) =>
    typeof value === 'string' && isAgentCall(value) ? AGENT_CALL : value,
  z.enum(['agent_call', 'native']),
)

export const functionPolicySchema = z.object({
  allow: z.array(z.string()).optional(),
  deny: z.array(z.string()).optional(),
  expose: exposeModeSchema.optional(),
})
export type FunctionPolicy = z.infer<typeof functionPolicySchema>

export const spawnOptionsSchema = z.object({
  system_prompt: z.string().nullish(),
  system_prompt_strategy: systemPromptStrategySchema.nullish(),
  // A mode this console build doesn't know (older or newer harness) degrades
  // the field, not the whole spawn card.
  mode: spawnModeSchema.nullish().catch(undefined),
  max_turns: z.number().nullish(),
  thinking_level: thinkingLevelSchema.nullish(),
  output: outputContractSchema.nullish(),
  functions: functionPolicySchema.nullish(),
  max_children: z.number().nullish(),
  pending_timeout_ms: z.number().nullish(),
})
export type SpawnOptions = z.infer<typeof spawnOptionsSchema>

/** `task` is string sugar or a full AgentMessage — we only read content[].text. */
export const taskMessageSchema = z
  .object({
    role: z.string().optional(),
    content: z.array(z.unknown()).optional(),
  })
  .passthrough()

export const spawnTaskSchema = z.union([z.string(), taskMessageSchema])
export type SpawnTask = z.infer<typeof spawnTaskSchema>

export const subagentDisplaySchema = z.object({
  name: z.string(),
  icon: z
    .enum([
      'agent',
      'code',
      'search',
      'terminal',
      'database',
      'test',
      'review',
      'docs',
      'design',
    ])
    .nullish()
    .catch(undefined),
  color: z
    .enum(['neutral', 'blue', 'purple', 'teal', 'green', 'amber', 'rose'])
    .nullish()
    .catch(undefined),
})
export type SubagentDisplay = z.infer<typeof subagentDisplaySchema>

export const spawnRequestSchema = z.object({
  task: spawnTaskSchema.optional(),
  display: subagentDisplaySchema.nullish(),
  model: z.string().nullish(),
  provider: z.string().nullish(),
  session_id: z.string().nullish(),
  parent_session_id: z.string().nullish(),
  /* harness-stamped on react-fired spawns, not caller-supplied */
  spawned_by_subscription_id: z.string().nullish(),
  reactive_depth: z.number().nullish(),
  options: spawnOptionsSchema.nullish(),
})
export type SpawnRequest = z.infer<typeof spawnRequestSchema>

/* ---------------- response ---------------- */

/** Direct-call acknowledgement. The common agent_call path instead
    resolves to the child's raw result value (free-form) — no schema. */
export const spawnResponseSchema = z.object({
  child_session_id: z.string(),
  child_turn_id: z.string(),
})
export type SpawnResponse = z.infer<typeof spawnResponseSchema>

/* ---------------- helpers ---------------- */

export function safeParseRequest<T>(
  schema: z.ZodType<T>,
  value: unknown,
): T | null {
  const parsed = schema.safeParse(value ?? {})
  return parsed.success ? parsed.data : null
}

/** True while the model is still writing the call: the harness rides a
    `_partial` flag and a bounded `_streaming` raw tail beside whatever
    fields it has reconstructed so far (router.rs `enrich_streaming_args`).
    A spawn request parsed from such input is hollow — no task, no policy —
    so a view that would describe the child from it describes nothing. */
export function isStreamingArguments(input: unknown): boolean {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return false
  const obj = input as Record<string, unknown>
  return typeof obj._streaming === 'string' || obj._partial === true
}

/** Flatten a task to display text: string passes through; an AgentMessage
    joins its `content[].text` blocks. */
export function taskText(task: SpawnTask | undefined | null): string | null {
  if (task == null) return null
  if (typeof task === 'string') return task.length > 0 ? task : null
  const parts: string[] = []
  for (const block of task.content ?? []) {
    if (!block || typeof block !== 'object') continue
    const obj = block as Record<string, unknown>
    if (
      obj.type === 'text' &&
      typeof obj.text === 'string' &&
      obj.text.length > 0
    ) {
      parts.push(obj.text)
    }
  }
  return parts.length > 0 ? parts.join('\n') : null
}
