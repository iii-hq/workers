import { type AdfNode, plainWords, readAdf } from './adf'

/** Code stays as it was written. */
const CODE =
  /((?:^|\n) {0,3}(`{3,}|~{3,})[\s\S]*?(?:\n {0,3}\2[^\n]*|$)|`+[^`\n]+`+)/

const TAGS =
  /<\/?(?:a|abbr|b|center|code|dd|del|details|div|dl|dt|em|font|h[1-6]|hr|i|ins|kbd|li|mark|ol|p|picture|pre|s|small|source|span|strong|sub|summary|sup|table|tbody|td|tfoot|th|thead|tr|u|ul|video)(?:\s[^<>]*)?\/?>/gi

const attribute = (tag: string, name: string) => {
  const found = new RegExp(
    `\\s${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`,
    'i',
  ).exec(tag)
  return found?.[1] ?? found?.[2] ?? ''
}

const COMMENT = /<!--[\s\S]*?-->/g

function withoutTags(text: string): string {
  return text
    .replace(COMMENT, '')
    .replace(/<img\s[^<>]*>/gi, (tag) => {
      const src = attribute(tag, 'src').replace(/[<>\s]/g, encodeURIComponent)
      const alt = attribute(tag, 'alt').replace(/[[\]\\]/g, '\\$&')
      return src ? `![${alt}](<${src}>)` : alt
    })
    .replace(/<summary(?:\s[^<>]*)?>([\s\S]*?)<\/summary>/gi, (_, words) => {
      const plain = String(words).replace(TAGS, '').trim()
      return plain ? `\n\n**${plain}**\n\n` : ''
    })
    .replace(/<br\s*\/?>/gi, (_, at, all: string) => {
      const line = all.slice(all.lastIndexOf('\n', at) + 1, at)
      return line.trimStart().startsWith('|') ? ' ' : '  \n'
    })
    .replace(TAGS, '')
}

/**
 * The console's Markdown shows HTML as it was typed, and services are full of
 * it: templates in comments, `<details>`, pictures as `<img>`. What it says
 * stays, as Markdown; no HTML is ever drawn.
 */
export function readableMarkdown(source: string): string {
  if (!source.includes('<')) return source
  return inProse(source, withoutTags)
}

/** Outside of code; each piece of it comes with its fence as a part of its own. */
const inProse = (source: string, change: (part: string) => string) =>
  source
    .split(CODE)
    .filter((_, index) => index % 3 !== 2)
    .map((part, index) => (index % 2 === 1 ? part : change(part)))
    .join('')

export const withoutComments = (source: string): string =>
  inProse(source, (part) => part.replace(COMMENT, ''))

const BLOCKS = new Set([
  'paragraph',
  'heading',
  'codeBlock',
  'listItem',
  'tableRow',
  'rule',
  'mediaSingle',
])

function adfWords(node: AdfNode): string {
  const { type, content, attrs } = node
  if (content.length === 0) return ends(type, plainWords(node))
  const title = typeof attrs.title === 'string' ? `${attrs.title}\n` : ''
  const inner = content.map(adfWords).join(type === 'tableRow' ? ' | ' : '')
  return ends(type, title + inner)
}

const ends = (type: string, words: string) =>
  BLOCKS.has(type) ? `${words.trimEnd()}\n` : words

/** The words of Atlassian's format, without its looks. */
export function adfText(value: string): string {
  try {
    const doc = readAdf(value)
    return doc ? adfWords(doc).trim() : value
  } catch {
    return value
  }
}
