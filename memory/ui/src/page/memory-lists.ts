/** Stateless list readers shared by the command palette and the page. */
import type { Host } from '@iii-dev/console-ui'
import * as z from 'zod'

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

const bankListSchema = z.object({ banks: z.array(z.unknown()).default([]) })
const memoryListSchema = z.object({
  memories: z.array(z.unknown()).default([]),
  total: z.number().default(0),
})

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
