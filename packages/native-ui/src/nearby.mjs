/**
 * Which file of the worker's a name in a Markdown is (catalogue 14, `media.nearby` in catalog.json), in plain JS. The iii
 * apps have their own; this is the reference their test vectors are worked out with (vectors/nearby.json).
 */
import { isSecretName, kindOf } from './face.mjs'

/** The path of `name`, as the file in `folder` says it; null when it is none. */
export function nearbyPath(nearby, name) {
  let path = name.trim().replace(/[?#].*$/s, '')
  const { address } = nearby
  let top = false
  if (address && path.startsWith(address)) {
    path = path.slice(address.length)
    top = true
  } else if (!path || path.startsWith('//') || /^[a-z][a-z0-9+.-]*:/i.test(path)) return null
  try {
    path = decodeURIComponent(path)
  } catch {
    return null
  }
  const parts = top || path.startsWith('/') ? [] : nearby.folder.split('/').filter(Boolean)
  for (const part of path.split('/')) {
    if (part === '..') {
      if (!parts.length) return null
      parts.pop()
    } else if (part && part !== '.') parts.push(part)
  }
  const whole = parts.join('/')
  return whole && !path.endsWith('/') && kindOf(whole, null) === 'picture' && !isSecretName(whole) ? whole : null
}

/** The file that the host reads for the picture `name`, as `media.file` has it; null when it is a link. */
export function nearbyFile(nearby, name) {
  const path = nearbyPath(nearby, name)
  return path === null ? null : { fn: nearby.fn, payload: { ...nearby.payload, [nearby.field]: path } }
}
