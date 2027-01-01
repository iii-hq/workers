import type { ContextCategories, ContextUsageReport } from './backend/types'

/** `harness::status` → `context.categories`, or null when it says nothing. */
export function parseContextCategories(raw: unknown): ContextCategories | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const record = raw as Record<string, unknown>
  const messages = (record.messages ?? {}) as Record<string, unknown>
  const count = (value: unknown) =>
    typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : 0
  const categories: ContextCategories = {
    system: count(record.system_prompt),
    summary: count(record.summary),
    skills: count(record.skills),
    tools: count(record.tools),
    user: count(messages.user),
    assistant: count(messages.assistant),
    results: count(messages.function_result) + count(messages.custom),
    hooks: count(record.hook_guidance),
    overhead: count(record.overhead),
  }
  // An agent another worker runs says only how much of its window it uses.
  return Object.values(categories).some((tokens) => tokens > 0)
    ? categories
    : null
}

export interface WindowPart {
  key: keyof ContextCategories
  label: string
  tokens: number
  /** One of the three the conversation is made of. */
  conversation?: boolean
}

const PARTS: readonly Omit<WindowPart, 'tokens'>[] = [
  { key: 'system', label: 'System prompt' },
  { key: 'summary', label: 'Summary of earlier messages' },
  { key: 'skills', label: 'Skills' },
  { key: 'tools', label: 'Function schemas' },
  { key: 'user', label: 'Your messages', conversation: true },
  { key: 'assistant', label: 'Assistant', conversation: true },
  { key: 'results', label: 'Function results', conversation: true },
  { key: 'hooks', label: 'Hook guidance' },
  { key: 'overhead', label: 'Overhead' },
]

/** What fills the window, in the order the harness assembles it; empty parts are left out. */
export function windowParts(
  report: Pick<ContextUsageReport, 'categories'> | undefined,
): WindowPart[] {
  const categories = report?.categories
  if (!categories) return []
  return PARTS.map((part) => ({
    ...part,
    tokens: categories[part.key],
  })).filter((part) => part.tokens > 0)
}

/** A share of the window as people read it; a sliver is `<1%`, never `0%`. */
export function sharePercent(tokens: number, capacity: number): string {
  if (!(capacity > 0) || tokens <= 0) return '0%'
  const percent = (tokens / capacity) * 100
  return percent < 1 ? '<1%' : `${Math.round(percent)}%`
}
