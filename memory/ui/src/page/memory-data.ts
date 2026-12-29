/**
 * Typed wrappers over the memory worker's `memory::*` functions for the
 * injected console page.
 *
 * Ported from the console's `lib/memory.ts`: the function ids, payload
 * shapes, and zod parsing are verbatim; every call takes the tab's `host`
 * and routes through `host.iii.call(...)`. The memory functions return
 * their result object directly (no `{ value }` envelope), so reads parse the
 * response as-is.
 *
 * Conventions: zod schemas with optional fields for cross-version tolerance,
 * `safeParse` + drop unparseable rows on reads, plain `call` on mutations
 * (errors propagate to the page hook).
 */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import * as z from 'zod'
import { mergeRule } from './rule-merge'

const provenanceSchema = z.object({
  session_id: z.string().nullish(),
  entry_id: z.string().nullish(),
  agent: z.string().nullish(),
})

const memorySchema = z.object({
  id: z.string(),
  text: z.string(),
  entities: z.array(z.string()).default([]),
  tags: z.array(z.string()).default([]),
  confidence: z.string().default('extracted'),
  corroboration: z.number().default(0),
  pinned: z.boolean().default(false),
  source: provenanceSchema.nullish(),
  created_at: z.number(),
  updated_at: z.number(),
  invalid_at: z.number().nullish(),
  superseded_by: z.string().nullish(),
  revision: z.number().default(0),
})
export type MemoryItem = z.infer<typeof memorySchema>

const bankInfoSchema = z.object({
  name: z.string(),
  description: z.string().default(''),
  memories: z.number().default(0),
  pinned: z.number().default(0),
  rules: z.number().default(0),
})
export type MemoryBank = z.infer<typeof bankInfoSchema>

const ruleSchema = z.object({
  name: z.string(),
  content: z.string(),
  updated_at: z.number().default(0),
})
export type MemoryRule = z.infer<typeof ruleSchema>

const bankListSchema = z.object({ banks: z.array(z.unknown()).default([]) })
const memoryListSchema = z.object({
  memories: z.array(z.unknown()).default([]),
  total: z.number().default(0),
})
const ruleListSchema = z.object({ rules: z.array(z.unknown()).default([]) })
const recallSchema = z.object({
  bank: z.string(),
  retrieval: z.string().default(''),
  memories: z
    .array(z.object({ memory: z.unknown(), score: z.number() }))
    .default([]),
})

const featureStatusSchema = z.object({
  state: z.string(),
  detail: z.string().optional(),
  last_error: z.string().optional(),
  backfill_error: z.string().optional(),
})
const providersSchema = z.object({
  extraction: featureStatusSchema,
  embeddings: featureStatusSchema,
})

/** What of memory does not run now, and why. `null`: everything does. */
export interface MemoryNotice {
  headline: string
  detail: string
}

/**
 * One notice for the page out of `memory::providers`. A feature turned off is
 * the operator's choice and is not told.
 */
export function noticeFrom(reply: unknown): MemoryNotice | null {
  const parsed = providersSchema.safeParse(reply)
  if (!parsed.success) return null
  const { extraction, embeddings } = parsed.data
  const problem = (feature: z.infer<typeof featureStatusSchema>) =>
    feature.state === 'blocked' || feature.state === 'unavailable'
      ? (feature.detail ?? feature.state)
      : feature.state === 'ready'
        ? feature.last_error
        : undefined
  const capture = problem(extraction)
  const meaning = problem(embeddings)
  if (capture === undefined && meaning === undefined) {
    const waiting = embeddings.state === 'ready' ? embeddings.backfill_error : undefined
    return waiting === undefined ? null : { headline: 'Some memories are recalled by words only', detail: waiting }
  }
  const blocked = extraction.state === 'blocked' || embeddings.state === 'blocked'
  return {
    headline:
      capture === undefined
        ? 'Recall matches words only'
        : meaning === undefined
          ? 'New chats are not remembered'
          : 'New chats are not remembered, and recall matches words only',
    detail: [...new Set([capture, meaning])]
      .filter((why) => why !== undefined)
      .concat(blocked ? ['Memory settings show what each provider would receive before you allow it.'] : [])
      .join('. '),
  }
}

export async function readNotice(host: Host): Promise<MemoryNotice | null> {
  return noticeFrom(await host.iii.call('memory::providers', {}))
}

export interface RecalledMemory {
  memory: MemoryItem
  score: number
  /** The bank holding it, when not the previewed one (its layer). */
  bank?: string
}

export function parseMemory(raw: unknown): MemoryItem | null {
  const parsed = memorySchema.safeParse(raw)
  return parsed.success ? parsed.data : null
}

export async function listBanks(host: Host): Promise<MemoryBank[]> {
  const res = await host.iii.call<unknown>('memory::bank::list', {})
  const parsed = bankListSchema.safeParse(res)
  if (!parsed.success) return []
  return parsed.data.banks
    .map((b) => bankInfoSchema.safeParse(b))
    .filter((p): p is { success: true; data: MemoryBank } => p.success)
    .map((p) => p.data)
}

export async function createBank(
  host: Host,
  name: string,
  description?: string,
): Promise<void> {
  await host.iii.call('memory::bank::create', { name, description })
}

export const MEMORIES_PAGE_SIZE = 100

export async function listMemories(
  host: Host,
  bank: string,
  includeSuperseded: boolean,
  offset = 0,
  limit = MEMORIES_PAGE_SIZE,
  tag: string | null = null,
): Promise<{ memories: MemoryItem[]; total: number }> {
  const res = await host.iii.call<unknown>('memory::list', {
    bank,
    limit,
    offset,
    include_superseded: includeSuperseded,
    ...(tag ? { tag } : {}),
  })
  const parsed = memoryListSchema.safeParse(res)
  if (!parsed.success) return { memories: [], total: 0 }
  return {
    memories: parsed.data.memories
      .map(parseMemory)
      .filter((m): m is MemoryItem => m !== null),
    total: parsed.data.total,
  }
}

export async function saveMemory(
  host: Host,
  bank: string,
  text: string,
  pinned: boolean,
): Promise<void> {
  await host.iii.call('memory::save', { bank, text, pinned })
}

export async function updateMemory(
  host: Host,
  bank: string,
  { id, revision }: MemoryItem,
  text: string,
): Promise<void> {
  await host.iii.call('memory::update', { bank, id, text, expected_memory: { revision } })
}

/** What the pin control does, said on the control itself. */
export function pinTitle(pinned: boolean): string {
  return pinned
    ? 'unpin (shown only when recalled; automatic consolidation allowed again)'
    : 'pin (always shown to the agent, newest pins first under a small cap; untouchable by every automatic path)'
}

export async function pinMemory(
  host: Host,
  bank: string,
  id: string,
  pinned: boolean,
): Promise<void> {
  await host.iii.call('memory::pin', { bank, id, pinned })
}

export async function deleteMemory(
  host: Host,
  bank: string,
  id: string,
): Promise<void> {
  await host.iii.call('memory::delete', { bank, id })
}

export async function listRules(
  host: Host,
  bank: string,
): Promise<MemoryRule[]> {
  const res = await host.iii.call<unknown>('memory::rule::list', { bank })
  const parsed = ruleListSchema.safeParse(res)
  if (!parsed.success) return []
  return parsed.data.rules
    .map((r) => ruleSchema.safeParse(r))
    .filter((p): p is { success: true; data: MemoryRule } => p.success)
    .map((p) => p.data)
}

/** `expected`: the content the caller last read; the worker refuses the
 * write as `rule_changed` when the rule holds anything else ('' = must not
 * exist yet). Omitted, it replaces unchecked. */
async function setRule(
  host: Host,
  bank: string,
  name: string,
  content: string,
  expected?: string,
): Promise<void> {
  await host.iii.call('memory::rule::set', {
    bank,
    name,
    content,
    ...(expected !== undefined ? { expected } : {}),
  })
}

const SAVE_TRIES = 3

/**
 * Saves a rule edited from `expected`. When something else wrote the rule
 * meanwhile (a learned correction, a promotion, a demotion), the draft is
 * merged with what the rule holds now and sent again, up to 3 tries. A
 * create or a delete is never merged, nor is a merge sent that would become
 * one: the refusal is thrown. Resolves to
 * what the rule holds after the write ('' once deleted), redacted and
 * already capped by the worker.
 */
export async function saveRule(
  host: Host,
  bank: string,
  name: string,
  content: string,
  expected: string,
): Promise<string> {
  let draft = content
  for (let attempt = 1; ; attempt++) {
    try {
      await setRule(host, bank, name, draft, expected)
      break
    } catch (err) {
      const mergeable = expected !== '' && draft.trim() !== ''
      if (
        attempt >= SAVE_TRIES ||
        !mergeable ||
        !errorMessage(err).includes('rule_changed')
      )
        throw err
      const theirs = await ruleContent(host, bank, name)
      const merged = mergeRule(expected, draft, theirs)
      // Deleted meanwhile, or merged down to nothing: a merge never turns
      // into a create or an unconfirmed delete.
      if (theirs === '' || merged.trim() === '') throw err
      draft = merged
      expected = theirs
    }
  }
  return ruleContent(host, bank, name)
}

async function ruleContent(
  host: Host,
  bank: string,
  name: string,
): Promise<string> {
  const rules = await listRules(host, bank)
  return rules.find((r) => r.name === name)?.content ?? ''
}

const tagsSchema = z.object({
  tags: z
    .array(z.object({ tag: z.string(), count: z.number().default(0) }))
    .default([]),
})

/** Distinct tags across a bank's live memories, most used first. */
export async function listTags(
  host: Host,
  bank: string,
): Promise<{ tag: string; count: number }[]> {
  const res = await host.iii.call<unknown>('memory::tags', { bank })
  const parsed = tagsSchema.safeParse(res)
  return parsed.success ? parsed.data.tags : []
}

/** Drop the worker's RAM state and re-read every bank from disk — picks
 * up hand-edited rule/memory files. */
export async function reloadStore(host: Host): Promise<void> {
  await host.iii.call('memory::reload', {})
}

const previewSchema = z.object({
  bank: z.string(),
  system_prompt_section: z.string().default(''),
  rules: z.number().default(0),
  rules_truncated: z.boolean().default(false),
  memories: z
    .array(
      z.object({
        memory: z.unknown(),
        score: z.number(),
        bank: z.string().nullish(),
      }),
    )
    .default([]),
  message: z.string().nullish(),
  retrieval: z.string().default(''),
})

export interface TurnPreview {
  systemPromptSection: string
  rules: number
  rulesTruncated: boolean
  memories: RecalledMemory[]
  message: string | null
  retrieval: string
}

/** The full injection dry-run: exactly what a turn on this bank would be
 * given for a hypothetical chat message — same code path as the hook. */
export async function preview(
  host: Host,
  bank: string,
  query: string,
): Promise<TurnPreview> {
  const res = await host.iii.call<unknown>('memory::preview', { bank, query })
  const parsed = previewSchema.safeParse(res)
  if (!parsed.success) {
    return {
      systemPromptSection: '',
      rules: 0,
      rulesTruncated: false,
      memories: [],
      message: null,
      retrieval: '',
    }
  }
  return {
    systemPromptSection: parsed.data.system_prompt_section,
    rules: parsed.data.rules,
    rulesTruncated: parsed.data.rules_truncated,
    memories: parsed.data.memories
      .map((r): RecalledMemory | null => {
        const memory = parseMemory(r.memory)
        return memory
          ? { memory, score: r.score, bank: r.bank ?? undefined }
          : null
      })
      .filter((r): r is RecalledMemory => r !== null),
    message: parsed.data.message ?? null,
    retrieval: parsed.data.retrieval,
  }
}

export async function recall(
  host: Host,
  bank: string,
  query: string,
  limit = 20,
): Promise<{ retrieval: string; memories: RecalledMemory[] }> {
  const res = await host.iii.call<unknown>('memory::recall', {
    bank,
    query,
    limit,
  })
  const parsed = recallSchema.safeParse(res)
  if (!parsed.success) return { retrieval: '', memories: [] }
  return {
    retrieval: parsed.data.retrieval,
    memories: parsed.data.memories
      .map((r) => {
        const memory = parseMemory(r.memory)
        return memory ? { memory, score: r.score } : null
      })
      .filter((r): r is RecalledMemory => r !== null),
  }
}

/**
 * Jump to the chat conversation a memory came from. The console page called
 * the conversations context's in-memory `select`; the injected page has no
 * such handle, so it persists the active id the console reads at load and
 * routes to the chat/traces view. The active conversation resolves on the
 * next console load.
 */
const ACTIVE_CONVERSATION_KEY = 'iii-chat-active'

export function openConversation(sessionId: string): void {
  if (!sessionId) return
  try {
    localStorage.setItem(ACTIVE_CONVERSATION_KEY, sessionId)
  } catch {
    // storage unavailable; the route change below still lands the user in chat
  }
  window.location.hash = '#/traces'
}
