import type { SkillCatalogEntry, SkillCatalogUpdate } from '@/types/chat'

/**
 * The harness re-sends the model its skill index as a durable transcript
 * entry whenever the directory changes (`harness/src/skills.rs`). The model
 * needs the whole `<available_skills>` block; a reader only needs to know
 * that the index moved and, on request, what is in it now. This turns the
 * block back into rows so the timeline can show a one-line marker with the
 * list behind a disclosure instead of a wall of text.
 */

const BLOCK = /<available_skills>([\s\S]*?)<\/available_skills>/
const ROW = /^-\s+\*\*(.+?)\*\*\s*(?:[—–-]\s*(.*))?$/
const REMOVED = /^skill guidance is no longer available/i

function decodeEntities(value: string): string {
  return value
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&amp;/g, '&')
}

/**
 * `null` when the text is not a skill-index update at all; the caller keeps
 * its plain-notice fallback so an unfamiliar harness message still shows.
 */
export function parseSkillUpdate(text: string): SkillCatalogUpdate | null {
  const trimmed = text.trim()
  if (REMOVED.test(trimmed)) return { available: false, entries: [] }
  const change = parseSkillChange(trimmed)
  if (change) return change
  const block = BLOCK.exec(trimmed)
  if (!block) return null
  const entries: SkillCatalogEntry[] = []
  for (const line of block[1].split('\n')) {
    const row = ROW.exec(line.trim())
    if (!row) continue
    const id = decodeEntities(row[1]).trim()
    if (!id) continue
    entries.push({ id, description: decodeEntities(row[2] ?? '').trim() })
  }
  return { available: true, entries }
}

/* The harness's delta line (`harness/src/skills.rs` change_notice):
   "Available skills changed: added a, b; removed c. Load one with …". */
const CHANGE =
  /^Available skills changed:\s*([\s\S]*?)\.\s*(?:Load one with[\s\S]*)?$/

function parseSkillChange(text: string): SkillCatalogUpdate | null {
  const match = CHANGE.exec(text)
  if (!match) return null
  const added: string[] = []
  const removed: string[] = []
  for (const part of match[1].split(';')) {
    const clause = /^\s*(added|removed)\s+([\s\S]+)$/i.exec(part)
    if (!clause) continue
    const ids = clause[2]
      .split(',')
      .map((id) => id.trim())
      .filter(Boolean)
    ;(clause[1].toLowerCase() === 'added' ? added : removed).push(...ids)
  }
  if (added.length === 0 && removed.length === 0) return null
  return {
    available: true,
    entries: [
      ...added.map((id) => ({ id, description: '' })),
      ...removed.map((id) => ({ id, description: 'Removed' })),
    ],
    change: { added, removed },
  }
}

/** The collapsed row's summary, after the noun ("Skills …"). */
export function skillUpdateSummary(update: SkillCatalogUpdate): string {
  if (!update.available) return 'unavailable'
  if (update.change) {
    const { added, removed } = update.change
    const parts = [
      added.length > 0 ? `${added.length} added` : '',
      removed.length > 0 ? `${removed.length} removed` : '',
    ].filter(Boolean)
    return `changed · ${parts.join(', ')}`
  }
  const n = update.entries.length
  return n === 1 ? 'updated · 1 available' : `updated · ${n} available`
}
