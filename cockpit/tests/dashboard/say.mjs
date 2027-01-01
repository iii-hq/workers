// A widget's settings read as one sentence, from its `say`: what the iii app's three devices do in the form of a
// widget. tests/dashboard/fixtures/say.json holds the cases they run too; tests/dashboard/declared.mjs reads every sentence there is.

const SLOT = /^\{([a-z][A-Za-z0-9_-]*)(?:(:)([^|]*)(\|.*)?)?\}$/s

/**
 * The pieces of a `say`: `{ text }`, `{ bracket }`, `{ odd }` for what is none of them, and the settings, with `on` and
 * `off` for a toggle's two wordings, else `words` for what one is by itself.
 */
export function pieces(say) {
  return (say.match(/\{[^{}]*\}|[[\]]|[^{}[\]]+|./gs) ?? []).map((piece) => {
    if (piece === '[' || piece === ']') return { bracket: piece }
    const slot = piece.match(SLOT)
    if (!slot) return /[{}]/.test(piece) ? { odd: piece } : { text: piece }
    const [, key, colon, on = '', off] = slot
    if (on) return { key, on, off: (off ?? '').slice(1) }
    return { key, inside: Boolean(colon), ...(off && { words: off.slice(1) }) }
  })
}

/** Whether the form shows a setting: at this size, and with what its `when` asks of another that is shown. */
function isShown(param, params, values, size, seen = []) {
  if (seen.includes(param.key)) return false
  if (size && param.sizes && !param.sizes.includes(size)) return false
  return Object.entries(param.when ?? {}).every(([key, wanted]) => {
    const other = params.find((one) => one.key === key)
    if (!other || !isShown(other, params, values, size, [...seen, param.key])) return false
    const value = values[key]
    return Array.isArray(value) ? value.includes(wanted) : value === wanted
  })
}

/** A label in the middle of a sentence: its first letter small, unless the second is a capital too ("CPU"). */
const small = (label) => (/^.\p{Lu}/u.test(label) ? label : label.replace(/^./u, (letter) => letter.toLowerCase()))
const joined = (words) => [words.slice(0, -1).join(', '), words.at(-1)].filter(Boolean).join(' and ')

const isEmpty = (value) => [value ?? ''].flat().every((one) => String(one).trim() === '')
/** Whether a setting is as it comes. An empty value is that only where the default is empty too. */
const isDefault = (value, set) =>
  JSON.stringify(value) === JSON.stringify(set) || (isEmpty(value) && isEmpty(set))

/** The words of a setting; `ours`: not what somebody chose; `unset`: nothing was chosen, and the words ask for it. */
function wordsOf(param, piece, value, options) {
  if (piece.words && param.kind !== 'toggle' && isDefault(value, param.default)) return { text: piece.words, ours: true }
  const label = small(param.label ?? param.key)
  const said = (one) => (piece.inside ? small(one) : one)
  const one = (value) => {
    const option = options?.find((option) => option.value === value)
    // Of a worker's own list, only what it is set to by itself is words; the rest are names.
    if (option) return param.kind !== 'from' || value === param.default ? said(option.label) : option.label
    return value === 'any' ? `any ${label}` : value
  }
  switch (param.kind) {
    case 'toggle':
      return { text: value ? piece.on : piece.off }
    case 'number':
      return { text: String(value) }
    default: {
      const chosen = [value].flat().map((value) => one(value).trim())
      if (chosen.some(Boolean)) return { text: joined(chosen.filter(Boolean)) }
      return { text: `which ${label}`, ours: true, unset: true }
    }
  }
}

/**
 * The sentence in parts: a text, or `{ key, text, unset? }` for a setting, which the person can press. `values` are the
 * widget's `params`, `options` by key what the function of a `from` answered (none: it did not come), `size` the
 * widget's.
 */
export function read(say, params, { values = {}, options = {}, size } = {}) {
  const all = Object.fromEntries(params.map((param) => [param.key, values[param.key] ?? param.default]))
  const known = (key) => params.find((param) => param.key === key)
  const parts = []
  let left = pieces(say)
  while (left.length) {
    const [piece, ...rest] = left
    left = rest
    if (piece.bracket === '[') {
      const end = left.findIndex((piece) => piece.bracket === ']')
      const optional = left.slice(0, end)
      const shown = optional.every(({ key }) => !key || isShown(known(key), params, all, size))
      left = [...(shown ? optional : []), ...left.slice(end + 1)]
    } else if (piece.key) {
      const param = known(piece.key)
      const words = wordsOf(param, piece, all[piece.key], param.options ?? options[piece.key])
      parts.push({ key: piece.key, ...words })
    } else parts.push(piece.text)
  }
  // Two texts side by side are one, and the quotes around a setting are for a person's words, not for ours.
  const said = []
  for (const part of parts) {
    const last = said.at(-1)
    if (typeof part !== 'string') {
      if (part.ours && typeof last === 'string') said.push(said.pop().replace(/“$/u, ''))
      said.push(part)
    } else if (typeof last === 'string') said.push(said.pop() + part)
    else said.push(last?.ours ? part.replace(/^”/u, '') : part)
  }
  // What asks is a question, and has one mark, at its end.
  if (said.some((part) => part.unset) && typeof said.at(-1) === 'string') said.push(said.pop().replace(/\.$/, '?'))
  return said
    .filter((part) => part !== '')
    .map((part) => (part.key ? { key: part.key, text: part.text, ...(part.unset && { unset: true }) } : part))
}

export const plain = (parts) => parts.map((part) => part.text ?? part).join('')
