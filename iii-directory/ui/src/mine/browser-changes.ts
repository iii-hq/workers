import { browserSettings } from './browser-settings'
import { allowed } from './browser-values'
import type { Result, Review, SetupRow } from './setup'

export function compareBrowser(review: Review): Review {
  const rows: SetupRow[] = []
  const left_out = [...review.left_out]
  for (const row of review.rows) {
    if (row.kind !== 'browser_setting') {
      rows.push(row)
      continue
    }
    const key = row.name
    const value = row.theirs['']
    if (!allowed(key, value) || Object.keys(row.theirs).length !== 1) {
      left_out.push(`This browser can’t use the setting ${key} from the file.`)
      continue
    }
    try {
      const old = localStorage.getItem(key)
      if (old !== null && !allowed(key, old)) {
        left_out.push(`The current value of ${key} can’t be put back.`)
        continue
      }
      rows.push({
        ...row,
        here: old === null ? {} : { '': old },
        state: old === null ? 'new' : old === value ? 'same' : 'differs',
      })
    } catch {
      left_out.push(`This browser can’t read ${key}.`)
    }
  }
  return { ...review, rows, left_out }
}

export function stillHere(row: SetupRow) {
  try {
    return allowed(row.name, row.theirs['']) && localStorage.getItem(row.name) === (row.here[''] ?? null)
  } catch {
    return false
  }
}

const undoKey = 'iii-directory:my-setup:before'
interface Previous {
  // The worker's way back from the same file; null when it wrote nothing.
  worker: string | null
  settings: { key: string; before: string | null; digest: string }[]
}

// Detect later edits even after Reload without saving the incoming value.
// FNV-1a works on HTTP consoles too, where crypto.subtle is unavailable.
function digest(value: string) {
  let hash = 0xcbf29ce484222325n
  for (const byte of new TextEncoder().encode(value)) {
    hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n)
  }
  return hash.toString(16)
}

export function previous(): Previous | null {
  try {
    const saved = JSON.parse(sessionStorage.getItem(undoKey) ?? 'null')
    if (!saved || (saved.worker !== null && typeof saved.worker !== 'string') || !Array.isArray(saved.settings))
      return null
    for (const setting of saved.settings) {
      if (
        typeof setting.digest !== 'string' ||
        !browserSettings.some(({ key }) => key === setting.key) ||
        (setting.before !== null && !allowed(setting.key, setting.before))
      )
        return null
    }
    return saved
  } catch {
    return null
  }
}

export function applyBrowser(rows: SetupRow[], result: Result) {
  const worker = result.way_back ?? null
  // Nothing was taken over: the last way back stays.
  if (!rows.length && worker === null) return false
  const settings: Previous['settings'] = []
  try {
    for (const row of rows) {
      settings.push({ key: row.name, before: row.here[''] ?? null, digest: digest(row.theirs['']) })
    }
    sessionStorage.removeItem(undoKey)
    sessionStorage.setItem(undoKey, JSON.stringify({ worker, settings: [] }))
  } catch {
    result.left.push('Couldn’t save the way back in this tab. No browser settings changed.')
    return false
  }
  const written: Previous['settings'] = []
  for (const [index, row] of rows.entries()) {
    if (!stillHere(row)) {
      result.left.push(`${row.name} changed since you looked. It stays as it is.`)
      continue
    }
    try {
      const next = [...written, settings[index]]
      sessionStorage.setItem(undoKey, JSON.stringify({ worker, settings: next }))
      localStorage.setItem(row.name, row.theirs[''])
      written.push(settings[index])
      result.taken++
    } catch {
      sessionStorage.setItem(undoKey, JSON.stringify({ worker, settings: written }))
      result.left.push(`This browser couldn’t save ${row.name}.`)
    }
  }
  return written.length > 0
}

export function restoreBrowser(saved: Previous, result: Result) {
  let reload = false
  for (const { key, before, digest: expected } of saved.settings) {
    try {
      const current = localStorage.getItem(key)
      if (!allowed(key, current) || (before !== null && !allowed(key, before)) || digest(current) !== expected) {
        result.left.push(`${key} changed since. It stays as it is.`)
        continue
      }
      if (before === null) localStorage.removeItem(key)
      else localStorage.setItem(key, before)
      result.taken++
      reload = true
    } catch {
      result.left.push(`This browser couldn’t put ${key} back.`)
    }
  }
  sessionStorage.removeItem(undoKey)
  return reload
}
