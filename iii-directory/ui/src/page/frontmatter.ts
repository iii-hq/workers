export interface FrontmatterField {
  key: string
  value: string
  present: boolean
  bare?: boolean
  raw?: string
}

interface FrontmatterParts {
  body: string
  eol: '\n' | '\r\n'
  hasFrontmatter: boolean
  yaml: string
}

function splitFrontmatter(content: string): FrontmatterParts {
  const eol = content.startsWith('---\r\n') ? '\r\n' : content.startsWith('---\n') ? '\n' : null
  if (!eol) {
    return { body: content, eol: '\n', hasFrontmatter: false, yaml: '' }
  }

  const rest = content.slice(3 + eol.length)
  const close = /\r?\n---(?:\r?\n|$)/.exec(rest)
  if (!close || close.index === undefined) {
    return { body: content, eol, hasFrontmatter: false, yaml: '' }
  }

  return {
    body: rest.slice(close.index + close[0].length),
    eol,
    hasFrontmatter: true,
    yaml: rest.slice(0, close.index),
  }
}

function joinFrontmatter(parts: FrontmatterParts): string {
  if (!parts.hasFrontmatter) return parts.body
  const body = parts.body ? `${parts.eol}${parts.body}` : ''
  return `---${parts.eol}${parts.yaml}${parts.eol}---${body}`
}

function fieldRange(lines: string[], key: string): [number, number] | null {
  const escaped = key.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const header = new RegExp(`^${escaped}\\s*:(.*)$`)
  const start = lines.findIndex((line) => header.test(line))
  if (start === -1) return null

  // Indented continuation lines belong to the field whatever its style
  // (block scalar, block list, nested map), so removing or replacing a
  // field never orphans its item lines. The items of a list may stand at
  // the margin too, with comments between them. What follows the last of
  // these lines, blank lines included, belongs to neither field.
  const value = lines[start].slice(lines[start].indexOf(':') + 1)
  const maybeList = /^\s*(?:[&!]\S*\s*)*(?:#.*)?$/.test(value)
  let end = start + 1
  for (let next = end; next < lines.length; next += 1) {
    const line = lines[next]
    if (/^[ \t]*\S/.test(line) && (/^[ \t]/.test(line) || (maybeList && /^-(?:\s|$)/.test(line)))) {
      end = next + 1
    } else if (line.trim() !== '' && !(maybeList && line.startsWith('#'))) {
      break
    }
  }
  return [start, end]
}

function decodeScalar(raw: string, continuation: string[]): string {
  const value = raw.trim()
  if (/^[>|]/.test(value)) {
    const populated = continuation.filter((line) => line.trim() !== '')
    const indent = populated.length ? Math.min(...populated.map((line) => line.match(/^[ \t]*/)?.[0].length ?? 0)) : 0
    const lines = continuation.map((line) => line.slice(indent))
    if (value.startsWith('|')) return lines.join('\n').replace(/\n+$/, '')

    const paragraphs: string[] = []
    let paragraph: string[] = []
    for (const line of lines) {
      if (line.trim() === '') {
        if (paragraph.length) paragraphs.push(paragraph.join(' '))
        paragraph = []
      } else {
        paragraph.push(line.trim())
      }
    }
    if (paragraph.length) paragraphs.push(paragraph.join(' '))
    return paragraphs.join('\n\n')
  }
  if (value.startsWith('"') && value.endsWith('"')) {
    try {
      return JSON.parse(value)
    } catch {
      return value.slice(1, -1)
    }
  }
  if (value.startsWith("'") && value.endsWith("'")) {
    return value.slice(1, -1).replace(/''/g, "'")
  }
  if (value === '~' || value === 'null') return ''
  return value.replace(/\s+#.*$/, '').trim()
}

/** Read the first present top-level YAML field, falling back to `defaultKey`. */
export function readFrontmatterField(
  content: string,
  keys: readonly string[],
  defaultKey = keys[0] ?? 'name',
): FrontmatterField {
  const { yaml } = splitFrontmatter(content)
  const lines = yaml ? yaml.split(/\r?\n/) : []
  for (const key of keys) {
    const range = fieldRange(lines, key)
    if (!range) continue
    const [start, end] = range
    const raw = lines[start].slice(lines[start].indexOf(':') + 1)
    return {
      key,
      raw: lines.slice(start, end).join(/\r\n/.test(yaml) ? '\r\n' : '\n'),
      value: decodeScalar(raw, lines.slice(start + 1, end)),
      present: true,
    }
  }
  return { key: defaultKey, value: '', present: false }
}

/** Replace one managed field while leaving every other YAML key untouched. */
export function setFrontmatterField(content: string, key: string, value: string, bare = false): string {
  const parts = splitFrontmatter(content)
  const lines = parts.yaml ? parts.yaml.split(/\r?\n/) : []
  const range = fieldRange(lines, key)
  const encoded = bare && /^[a-z0-9_-]*$/.test(value) ? value : JSON.stringify(value)
  const replacement = `${key}: ${encoded}`
  if (range) lines.splice(range[0], range[1] - range[0], replacement)
  else lines.push(replacement)

  return joinFrontmatter({
    ...parts,
    hasFrontmatter: true,
    yaml: lines.join(parts.eol),
  })
}

/** Hide managed form fields from the markdown editor, retaining advanced YAML. */
export function withoutFrontmatterFields(content: string, keys: readonly string[]): string {
  const parts = splitFrontmatter(content)
  if (!parts.hasFrontmatter) return content

  const lines = parts.yaml ? parts.yaml.split(/\r?\n/) : []
  for (const key of new Set(keys)) {
    const range = fieldRange(lines, key)
    if (range) lines.splice(range[0], range[1] - range[0])
  }
  const yaml = lines.join(parts.eol).trim()
  return yaml ? joinFrontmatter({ ...parts, yaml }) : parts.body
}

/** Put hidden managed fields back before sending the full document to save. */
export function restoreFrontmatterFields(source: string, fields: readonly FrontmatterField[]): string {
  return fields.reduce((content, field) => {
    if (!field.present) return content
    if (!field.raw) {
      return setFrontmatterField(content, field.key, field.value, field.bare)
    }

    const parts = splitFrontmatter(content)
    const lines = parts.yaml ? parts.yaml.split(/\r?\n/) : []
    const range = fieldRange(lines, field.key)
    const replacement = field.raw.split(/\r?\n/)
    if (range) lines.splice(range[0], range[1] - range[0], ...replacement)
    else lines.push(...replacement)
    return joinFrontmatter({
      ...parts,
      hasFrontmatter: true,
      yaml: lines.join(parts.eol),
    })
  }, source)
}

export function frontmatterBody(content: string): string {
  return splitFrontmatter(content).body
}

/** Replace only the markdown body, preserving frontmatter bytes and EOLs. */
export function setFrontmatterBody(content: string, body: string): string {
  return joinFrontmatter({ ...splitFrontmatter(content), body })
}

/** Decode one list item scalar (bare, quoted, or ~/null). */
function decodeItem(raw: string): string {
  return decodeScalar(raw, [])
}

/** Read a top-level string-list field: flow style (`skills: [a, b]`) or
 * block style (`skills:` + `  - a` lines). A scalar value yields a
 * single-item list; `[]`, `~`, or an empty value yield `[]`. */
export function readFrontmatterStringList(
  content: string,
  key: string,
): { values: string[]; present: boolean } {
  const { yaml } = splitFrontmatter(content)
  const lines = yaml ? yaml.split(/\r?\n/) : []
  const range = fieldRange(lines, key)
  if (!range) return { values: [], present: false }
  const [start, end] = range
  const raw = lines[start].slice(lines[start].indexOf(':') + 1).trim()

  if (raw.startsWith('[')) {
    const inner = raw.replace(/^\[/, '').replace(/\]\s*$/, '')
    const values = inner
      .split(',')
      .map((item) => decodeItem(item.trim()))
      .filter((item) => item !== '')
    return { values, present: true }
  }
  if (raw === '' || raw === '~' || raw === 'null') {
    const values = lines
      .slice(start + 1, end)
      .map((line) => line.trim())
      .filter((line) => line.startsWith('-'))
      .map((line) => decodeItem(line.slice(1).trim()))
      .filter((item) => item !== '')
    return { values, present: true }
  }
  // Scalar where a list was expected — treat as one item.
  return { values: [decodeItem(raw)].filter((item) => item !== ''), present: true }
}

/** Write a top-level string-list field in flow style
 * (`skills: [a, b]`); an empty list removes the field entirely. */
export function setFrontmatterStringList(
  content: string,
  key: string,
  values: readonly string[],
): string {
  if (values.length === 0) return withoutFrontmatterFields(content, [key])
  const encoded = values
    .map((value) =>
      /^[a-zA-Z0-9_/.-]+$/.test(value) ? value : JSON.stringify(value),
    )
    .join(', ')
  const parts = splitFrontmatter(content)
  const lines = parts.yaml ? parts.yaml.split(/\r?\n/) : []
  const range = fieldRange(lines, key)
  const replacement = `${key}: [${encoded}]`
  if (range) lines.splice(range[0], range[1] - range[0], replacement)
  else lines.push(replacement)
  return joinFrontmatter({
    ...parts,
    hasFrontmatter: true,
    yaml: lines.join(parts.eol),
  })
}

/** Whether a top-level field is absent or a directly editable boolean. */
export function frontmatterFieldIsSimpleBoolean(
  content: string,
  key: string,
): boolean {
  const parts = splitFrontmatter(content)
  if (!parts.hasFrontmatter) return true
  const lines = parts.yaml.split(/\r?\n/)
  const escaped = key.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const header = new RegExp(`^${escaped}\\s*:`)
  const occurrences = parts.yaml.split(key).length - 1
  if (occurrences === 0) return true
  if (occurrences !== 1) return false
  const start = lines.findIndex((line) => header.test(line))
  if (start < 0) return false
  if (
    !new RegExp(
      `^${escaped}\\s*:\\s*(?:true|True|TRUE|false|False|FALSE)\\s*$`,
    ).test(lines[start])
  )
    return false
  for (let index = start + 1; index < lines.length; index += 1) {
    if (!lines[index].trim()) continue
    return !/^[ \t]/.test(lines[index])
  }
  return true
}
