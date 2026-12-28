/**
 * Whether the store may keep a file picked as `name` under `stored`. A second
 * file of one name gets a number before its extension there (`image-2.png`),
 * and names are kept trimmed and in NFC, so `café.png` from a Mac's disk comes
 * back as other characters. See `session-manager/src/names.rs`.
 */
export type NameKept = 'same' | 'numbered' | null

export function nameKept(name: string, stored: string): NameKept {
  const picked = name.trim().normalize('NFC')
  const kept = stored.normalize('NFC')
  if (picked === kept) return 'same'
  // Which dot its extension starts at is the store's to say: any will do.
  for (const number of kept.matchAll(/-([2-9]|[1-9]\d+)(?=\.|$)/g)) {
    const end = number.index + number[0].length
    if (kept.slice(0, number.index) + kept.slice(end) === picked)
      return 'numbered'
  }
  return null
}
