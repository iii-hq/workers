/**
 * The Markdown of issues, pull requests and artifacts, which strangers write:
 * GitHub's HTML in it becomes Markdown, a comment goes away, `<details>`
 * becomes a fold, and pictures and videos are taken out where a host draws
 * them. Nothing here is ever run or opened by itself.
 *
 * Every pattern is fixed and walks the text once: a text can be 20,000
 * characters of anything, and a step of the script has 250 ms on a phone.
 */

import { type HostFile, type JsonObject, parseUrl } from '@iii-dev/native-ui'
import type { Ref } from './api'
import { beginning, WHOLE } from './much'

export interface Shot {
  url: string
  alt: string
}

export type Block =
  | { kind: 'text'; text: string }
  | { kind: 'fold'; title: string; blocks: Block[] }
  | { kind: 'compare'; before: Shot; after: Shot; names: [string, string] }
  | { kind: 'picture'; shot: Shot }
  | { kind: 'video'; url: string }

/** What the worker may fetch: it checks again. */
export function isReadable(url: string): boolean {
  // A name or a port in the address is never one of GitHub's.
  const [, host, path] = /^https:\/\/([a-z.]+)\/([^?#\s]*)/i.exec(url) ?? []
  if (host === undefined) return false
  if (host.toLowerCase() !== 'github.com')
    return /^(?:raw|user-images|private-user-images)\.githubusercontent\.com$/i.test(host)
  const parts = path.split('/')
  if (parts.includes('..')) return false
  if (parts[0] === 'user-attachments') return parts[1] === 'assets' && parts.length === 3 && !!parts[2]
  return (
    (parts[2] === 'assets' && parts.length === 5) || ((parts[2] === 'raw' || parts[2] === 'blob') && parts.length > 4)
  )
}

export const MEDIA = 'github::pr::artifact-media'
/** How wide the worker makes a picture smaller, in pixels. */
export const SMALL = [384, 768, 1152, 1600]

/** The bytes there never change: an attachment has an id of its own, and a commit its files. Those of a branch do. */
export const isFixed = (url: string): boolean =>
  !/\.\.|%2e/i.test(url) &&
  /^https:\/\/(?:user-images\.githubusercontent\.com\/|github\.com\/(?:user-attachments\/assets\/|[^/]+\/[^/]+\/(?:assets\/\d+\/|(?:raw|blob)\/[\da-f]{40}\/))|raw\.githubusercontent\.com\/[^/]+\/[^/]+\/[\da-f]{40}\/)/i.test(
    url,
  )

/**
 * The bytes of a video or a picture, of this one with `width` made smaller.
 * With a key the app keeps them on the device, 7 days at most, those of a
 * private repository too. So a key says who may see them, and so does the
 * payload: the worker answers `who` and nobody else. While it isn't known who
 * that is there is none.
 */
export const fileOf = (r: Ref, url: string, who = '', width = 0): HostFile => {
  const payload: JsonObject = { repo: r.repo, number: r.number, url }
  if (width) payload.width = width
  if (who) payload.login = who
  return { fn: MEDIA, payload, ...(who && isFixed(url) ? { key: who } : {}) }
}

const attribute = (tag: string, name: string): string => {
  const at = new RegExp(`[\\s"']${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i').exec(tag)
  return (at?.[1] ?? at?.[2] ?? at?.[3] ?? '').replace(/&amp;/g, '&')
}

/** The address of an `<img>`, as the Markdown it becomes writes it. */
const source = (tag: string): string => attribute(tag, 'src').replace(/[ ()]/g, encodeURIComponent)
const IMG = /<img(?:\s[^<>]*)?>/gi

export type Sizes = Record<string, { w: number; h: number }>
/** What a text's own `<img>` say of their size: a picture has its shape before it is there. */
export function sizesIn(text: string): Sizes {
  const out: Sizes = {}
  for (const [tag] of text.matchAll(IMG)) {
    const [w, h] = ['width', 'height'].map((name) => Number(attribute(tag, name)))
    if (w >= 1 && h >= 1 && w <= 8192 && h <= 8192) out[source(tag)] = { w, h }
  }
  return out
}

/** What a tag becomes. The ones that only dress the text go, and one that is not HTML of a text stays as it is. */
const TAGS = new Map<string, string>()
for (const [names, mark] of [
  ['b strong', '**'],
  ['i em', '_'],
  ['s del strike', '~~'],
  ['code kbd samp tt', '`'],
  ['hr', '\n---\n'],
  ['ul ol', ''],
  ['p div span center sub sup ins section article picture source font small big u nobr dl dt dd', ''],
  ['figure figcaption table thead tbody tr td th summary details', ''],
])
  for (const name of names.split(' ')) TAGS.set(name, mark)
const TAG = /<(\/?)([a-z][a-z1-6]*)(?:\s[^<>]*)?\/?>/gi
const inline = (line: string): string => {
  if (!/<\/?[a-z]/i.test(line)) return line
  const row = line.includes('|')
  const out = line.replace(TAG, (tag, end, named) => {
    const name = named.toLowerCase()
    if (name === 'img') {
      const src = source(tag)
      return src ? `![${attribute(tag, 'alt').replace(/[[\]\n]/g, ' ')}](${src})` : ''
    }
    if (name === 'br') return row ? ' ' : '  \n'
    if (name === 'li') return end ? '' : '\n- '
    if (/^h[1-6]$/.test(name)) return end ? '\n' : `\n${'#'.repeat(Number(name[1]))} `
    return TAGS.get(name) ?? tag
  })
  return out.includes('<a') || out.includes('<A')
    ? out.replace(/<a(?:\s[^<>]*)?>([^<]{0,500})<\/a>/gi, (tag, text) => {
        const href = attribute(tag, 'href')
        return /^https?:\/\//.test(href) ? `[${text}](${href.replace(/[ ()]/g, encodeURIComponent)})` : text
      })
    : out
}

/** Applies `change` outside `code`. */
const outsideCode = (line: string, change: (s: string) => string): string =>
  line.indexOf('`') !== line.lastIndexOf('`')
    ? line
        .split(/(`+[^`]*`+)/)
        .map((part, i) => (i % 2 ? part : change(part)))
        .join('')
    : change(line)

const ALERT = /^(\s*>\s*)\[!(note|tip|important|warning|caution)\]\s*$/i
/** `#482` and `acme/mailer#96` as links of our own; what is a link already stays. */
const references = (line: string): string =>
  line.includes('#')
    ? line.replace(
        /(\[[^[\]]{0,1000}\]\([^()\n]{0,2300}\))|(^|[\s(,;:"“>*_])((?:[\w.-]+\/[\w.-]+)?#\d{1,7})(?![\w-])/g,
        (all, link, lead, ref) => (link ? all : `${lead}[${ref}](ref:${ref})`),
      )
    : line

const PICTURE = /!\[([^[\]]{0,1000})\]\(\s{0,9}<?([^\s()<>]{1,2000})(?=[\s)>])>?(?:\s[^()\n]{0,300})?\)/
const PICTURES = new RegExp(PICTURE.source, 'g')
/** A picture that can't be fetched is a link to it. */
const faraway = (line: string): string =>
  line.includes('![')
    ? line.replace(PICTURES, (all, alt, url) => (isReadable(url) ? all : `[${alt || 'Picture'}](${url})`))
    : line

const cells = (row: string): string[] =>
  row
    .trim()
    .replace(/^\||\|$/g, '')
    .split('|')
    .map((c) => c.trim())
const shotOf = (cell: string): Shot | null => {
  const m = PICTURE.exec(cell)
  return m && m[0] === cell && isReadable(m[2]) ? { alt: m[1], url: m[2] } : null
}
const plain = (s: string): string => s.replace(/[*_`]/g, '').trim()

const SPECIAL = /[<|!#[]|https:/
/** The most folds a text has, and how deep they go. */
const [FOLDS, DEEP] = [60, 5]

/** A text as the blocks a page draws, one under the other. */
export function blocks(markdown: string): Block[] {
  const lines = markdown
    .replace(/\r\n?/g, '\n')
    .replace(/\n{40,}/g, '\n\n')
    .split('\n')
  const root: Block[] = []
  const open: { title: string; into: Block[] }[] = [{ title: '', into: root }]
  let kept: string[] = []
  let fence = ''
  let folds = 0
  // Folds that stand open, whose end is still to come.
  let flat = 0
  const flush = () => {
    const text = kept.join('\n').trim()
    kept = []
    if (text) open[open.length - 1].into.push({ kind: 'text', text })
  }
  const put = (block: Block) => {
    flush()
    open[open.length - 1].into.push(block)
  }
  for (let n = 0; n < lines.length; n++) {
    let line = lines[n]
    if (!line) {
      kept.push(line)
      continue
    }
    const trimmed = line.trimStart()
    if (fence) {
      kept.push(line)
      if (trimmed.startsWith(fence)) fence = ''
      continue
    }
    const mark = trimmed[0] === '`' || trimmed[0] === '~' ? /^(```+|~~~+)/.exec(trimmed)?.[1] : undefined
    if (mark) {
      fence = mark
      kept.push(line)
      continue
    }
    // Most lines are only words.
    if (!SPECIAL.test(line)) {
      kept.push(line)
      continue
    }
    // Comments, over as many lines as they take; one never closed hides the rest, as on GitHub.
    for (let at = line.indexOf('<!--'); at >= 0; at = line.indexOf('<!--')) {
      let end = line.indexOf('-->', at + 4)
      let rest = line
      while (end < 0 && n + 1 < lines.length) {
        rest = lines[++n]
        end = rest.indexOf('-->')
      }
      line = line.slice(0, at) + (end < 0 ? '' : rest.slice(end + 3))
    }
    const tags = line.includes('<')
    const details = tags && /<details(?:\s[^<>]*)?>/i.exec(line)
    if (details && (folds >= FOLDS || open.length > DEEP)) {
      // Enough of them: the rest stand open, one under the other.
      const all = line.split(/<details(?:\s[^<>]*)?>/i)
      flat += all.length - 1
      line = all.join('')
    } else if (details) {
      folds++
      if (line.slice(0, details.index).trim()) kept.push(line.slice(0, details.index))
      // Its title: here, or in the lines right under.
      let head = line.slice(details.index + details[0].length)
      for (let more = 0; more < 6 && !/<\/summary>/i.test(head) && n + 1 < lines.length; more++)
        head += `\n${lines[++n]}`
      const summary = /<summary(?:\s[^<>]*)?>([\s\S]*?)<\/summary>/i.exec(head)
      const title = summary ? plain(inline(summary[1]).replace(/\s+/g, ' ')) : ''
      const rest = summary ? head.slice(summary.index + summary[0].length) : head
      flush()
      const into: Block[] = []
      open[open.length - 1].into.push({ kind: 'fold', title: title || 'Details', blocks: into })
      open.push({ title, into })
      lines.splice(n + 1, 0, ...rest.split('\n'))
      continue
    }
    const close = tags ? line.search(/<\/details>/i) : -1
    if (close >= 0) {
      if (line.slice(0, close).trim()) kept.push(outsideCode(line.slice(0, close), inline))
      if (flat) flat--
      else {
        flush()
        if (open.length > 1) open.pop()
      }
      const rest = line.slice(close + 10)
      if (rest.trim()) lines.splice(n + 1, 0, rest)
      continue
    }
    if (tags || /^https:/i.test(trimmed)) {
      const video = trimmed.trim()
      const tagged = /^<video(?:\s[^<>]*)?>/i.exec(video)
      const src = tagged ? attribute(tagged[0], 'src') : video
      if ((tagged || /^https:\/\/github\.com\/\S*\/assets\/\S+$/.test(video)) && isReadable(src)) {
        put({ kind: 'video', url: src })
        continue
      }
    }
    if (tags) line = outsideCode(line, inline)
    if (trimmed[0] === '>')
      line = line.replace(
        ALERT,
        (_, quote, word) => `${quote}**${word[0].toUpperCase()}${word.slice(1).toLowerCase()}**\n>`,
      )
    // Before | After over two pictures.
    if (line.includes('|') && /^[\s|:-]*--[\s|:-]*$/.test(lines[n + 1] ?? '')) {
      const names = cells(line).map(plain)
      const pairs: [Shot, Shot][] = []
      let at = n + 2
      for (; at < lines.length && lines[at].includes('|'); at++) {
        const [a, b, ...more] = cells(outsideCode(lines[at], inline)).map(shotOf)
        if (!a || !b || more.length) break
        pairs.push([a, b])
      }
      if (names.length === 2 && pairs.length && !(lines[at] ?? '').includes('|')) {
        for (const [before, after] of pairs)
          put({ kind: 'compare', before, after, names: [names[0] || 'Before', names[1] || 'After'] })
        n = at - 1
        continue
      }
    }
    // A picture alone on its line has a page of its own to open.
    const alone = line.includes('![') && shotOf(line.trim())
    if (alone) {
      put({ kind: 'picture', shot: alone })
      continue
    }
    line = faraway(line)
    kept.push(line.includes('#') ? outsideCode(line, references) : line)
  }
  flush()
  return root
}

/** The pictures still inside a text, for the host's Markdown. */
export function imagesIn(text: string): string[] {
  const out: string[] = []
  if (!text.includes('![')) return out
  for (const m of text.matchAll(PICTURES))
    if (isReadable(m[2]) && !out.includes(m[2]) && out.length < 64) out.push(m[2])
  return out
}

/** Every picture and video of the blocks, in order, with what it is compared with. */
export interface Frame {
  url: string
  alt: string
  video: boolean
  before: Shot | null
}
export const framesOf = (text: string): Frame[] => frames(blocks(beginning(text, WHOLE)))
/** The pictures at `i` and one step from it, the next first, each with how it was. */
export const around = (all: readonly Frame[], i: number): string[] =>
  [i, i + 1, i - 1].flatMap((n) => {
    const f = all[n]
    return !f || f.video ? [] : f.before ? [f.url, f.before.url] : [f.url]
  })
function frames(all: readonly Block[]): Frame[] {
  const out: Frame[] = []
  for (const b of all) {
    if (b.kind === 'picture') out.push({ ...b.shot, video: false, before: null })
    else if (b.kind === 'compare') out.push({ ...b.after, video: false, before: b.before })
    else if (b.kind === 'video') out.push({ url: b.url, alt: '', video: true, before: null })
    else if (b.kind === 'fold') out.push(...frames(b.blocks))
    else
      for (const m of b.text.matchAll(PICTURES))
        if (isReadable(m[2])) out.push({ url: m[2], alt: m[1], video: false, before: null })
  }
  return out
}

/** Where on an item a link leads: one of the tabs of a pull request, or one of its artifacts. */
export interface Goal {
  repo: string
  number: number
  tab?: 'artifacts' | 'checks' | 'files'
  artifact?: number
}

const TAB_OF: Record<string, Goal['tab']> = {
  artifacts: 'artifacts',
  checks: 'checks',
  files: 'files',
  changes: 'files',
}

/**
 * Where a link of a text goes: another item, or an address the person is asked
 * about. What has no page here, as one commit or a `.diff`, is an address.
 */
export function target(href: string, from: string): Goal | { url: string } | null {
  const own = /^ref:(?:([\w.-]+\/[\w.-]+))?#(\d+)$/.exec(href)
  if (own) return { repo: own[1] ?? from, number: Number(own[2]) }
  const u = parseUrl(href)
  if (!u || (u.protocol !== 'https:' && u.protocol !== 'http:')) return null
  const page = /^(?:www\.)?github\.com$/.test(u.host)
    ? /^\/([\w.-]+\/[\w.-]+)\/(?:issues\/(\d+)|pull\/(\d+)(?:\/(commits|checks|files|changes|artifacts)(?:\/(\d+))?)?)\/?$/.exec(
        u.pathname,
      )
    : null
  // A number after a part is an artifact's; after another it is a commit's short name.
  if (!page || (page[5] && page[4] !== 'artifacts')) return { url: href }
  const to: Goal = { repo: page[1], number: Number(page[2] ?? page[3]) }
  if (page[5]) return { ...to, artifact: Number(page[5]) }
  const tab = TAB_OF[page[4] ?? '']
  return tab ? { ...to, tab } : to
}

/**
 * Somebody else's words for a new chat: each line quoted, so none of them
 * reads as the person's own instruction, and cut. Of what a program printed
 * the `end` says how it ended.
 */
export function quoted(words: string, max = 4000, end = false): string {
  const own = words.trim()
  const cut =
    own.length <= max ? own : end ? `[…]\n${own.slice(-max).trimStart()}` : `${own.slice(0, max).trimEnd()}\n[…]`
  return (
    cut
      // Every character that a reader may take for the end of a line.
      // biome-ignore lint/suspicious/noControlCharactersInRegex: some readers end a line there
      .split(/\r\n?|[\n\v\f\u001c-\u001e\u0085\u2028\u2029]/)
      .map((l) => `> ${l}`.trimEnd())
      .join('\n')
  )
}

/** The first words of a text in one paragraph: no pictures, links by their name, no marks. */
export const said = (md: string): string =>
  blocks(beginning(md, 800))
    .flatMap((b) => (b.kind === 'text' ? [b.text] : []))
    .join(' ')
    .replace(/!?\[([^\]\n]*)\]\([^)\s]*\)/g, '$1')
    .replace(/^ {0,3}(?:#{1,6} |> ?|[-*+] )/gm, '')
    .replace(/[*`]/g, '')
    .replace(/\s+/g, ' ')
    .trim()
