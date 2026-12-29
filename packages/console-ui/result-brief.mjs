/**
 * The brief of a long function result, as session-manager makes it
 * (`session-manager/src/brief.rs`). For tests: a renderer that lists a
 * function in `rowFromBrief` compares its closed row's words with the whole
 * output and with this. Checked against the same cases as the Rust
 * (`session-manager/tests/golden/result-briefs.json`).
 */

const WHOLE_UP_TO = 2048
const LINE_CHARS = 160
const ITEMS = 20
const MAX_DEPTH = 8

const bytesOf = (value) => new TextEncoder().encode(JSON.stringify(value)).length
const sizeOf = (content, details) => [...content, details].reduce((sum, value) => sum + bytesOf(value), 0)
const isRecord = (value) => typeof value === 'object' && value !== null && !Array.isArray(value)

/** Whether `value` says of itself that it failed, in one of the ways tools do. */
function failed(value) {
  if (!isRecord(value)) return false
  const { error } = value
  const code = 'exit_code' in value ? value.exit_code : value.exitCode
  return (
    (error !== undefined && error !== null && error !== false && error !== '') ||
    value.is_error === true ||
    value.success === false ||
    value.ok === false ||
    value.timed_out === true ||
    (code !== undefined && code !== 0) ||
    ['failed', 'error', 'timeout', 'denied'].includes(value.status)
  )
}

function cutText(text) {
  const chars = (line) => Array.from(line).slice(0, LINE_CHARS).join('')
  if (Array.from(text).length <= 2 * LINE_CHARS) return text
  const lines = text
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
  const first = chars(lines[0] ?? '')
  return lines.length > 1 ? `${first}\n…\n${chars(lines.at(-1))}` : `${first}…`
}

function cut(value, depth) {
  if (typeof value === 'string') return cutText(value)
  if (typeof value !== 'object' || value === null) return value
  if (depth === MAX_DEPTH) return null
  if (Array.isArray(value)) {
    let more = ITEMS
    return value.map((item, i) => {
      const keep = i < ITEMS || (more > 0 && failed(item))
      if (i >= ITEMS && keep) more -= 1
      return keep ? cut(item, depth + 1) : null
    })
  }
  return Object.fromEntries(
    Object.entries(value).map(([key, field]) => [
      key,
      value.type === 'image' && key === 'data' ? '' : cut(field, depth + 1),
    ]),
  )
}

/** Also when a part of it does, as in `{ job: { exit_code: 1 } }`. */
const anyFailed = (details) => failed(details) || (isRecord(details) && Object.values(details).some(failed))

// A batch can carry pictures inside its results, even past the list cut.
function hasPicture(value, depth) {
  if (depth > MAX_DEPTH) return false
  if (typeof value === 'string') return value.startsWith('data:image/')
  if (!value || typeof value !== 'object') return false
  if (value.type === 'image' && typeof value.data === 'string') return true
  return Object.values(value).some((field) => hasPicture(field, depth + 1))
}

/** The brief of a result that is no error, or null when it travels whole. */
export function briefOf({ content, details }) {
  const bytes = sizeOf(content, details)
  if (bytes <= WHOLE_UP_TO || anyFailed(details)) return null
  if (typeof details?.status === 'string' && Array.from(details.status).length > 2 * LINE_CHARS) return null
  if (hasPicture(details, 0)) return null
  const brief = {
    bytes,
    content: content.map((block) => cut(block, 0)),
    details: cut(details, 0),
  }
  return sizeOf(brief.content, brief.details) * 2 <= bytes ? brief : null
}
