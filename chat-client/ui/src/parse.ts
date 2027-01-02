/**
 * What people write in a chat, read as they mean it: a line is a line, and the few marks everyone knows. Nothing
 * here loads anything: a picture linked in a message would tell its server who read a private conversation.
 */

import { namedAt } from './names'

export type Inline =
  | { is: 'text'; text: string }
  | { is: 'code'; text: string }
  | { is: 'strong' | 'em' | 'del'; children: Inline[] }
  | { is: 'link'; href: string; children: Inline[] }
  | { is: 'person'; name: string; text: string }
  | { is: 'everyone'; text: string }
  | { is: 'channel'; name: string; text: string }
  | { is: 'emoji'; name: string; text: string }
  | { is: 'break' }

export type Block =
  | { is: 'text'; children: Inline[] }
  | { is: 'heading'; children: Inline[] }
  | { is: 'quote'; blocks: Block[] }
  | { is: 'list'; ordered: boolean; start: number; items: { depth: number; children: Inline[] }[] }
  | { is: 'code'; language: string; text: string }

export interface Names {
  /** The people of the team, by what stands for them after an `@`: see `calledBy` in names.ts. */
  people: ReadonlyMap<string, string>
  channels: ReadonlySet<string>
  /** The team's own. */
  emoji: ReadonlySet<string>
}

const EVERYONE = new Set(['channel', 'here', 'everyone', 'all'])

export const INLINE = new RegExp(
  [
    String.raw`(?<tick>\x60+)(?<code>[^\n]*?[^\x60\n])\k<tick>(?!\x60)`,
    String.raw`\*\*(?<strong>\S(?:[^\n]*?\S)??)\*\*`,
    String.raw`~~(?<del>\S(?:[^\n]*?\S)??)~~`,
    String.raw`(?<![\p{L}\p{N}~])~(?<wave>[^\s~](?:[^~\n]*[^\s~])?)~(?![\p{L}\p{N}~])`,
    String.raw`(?<![\p{L}\p{N}*])\*(?<star>[^\s*](?:[^*\n]*[^\s*])?)\*(?![\p{L}\p{N}*])`,
    String.raw`(?<![\p{L}\p{N}_])_(?<under>[^\s_](?:[^_\n]*[^\s_])?)_(?![\p{L}\p{N}_])`,
    String.raw`!?\[(?<label>[^\]\n]+)\]\((?<href>(?:https?:\/\/|mailto:)[^\s)]+)\)`,
    String.raw`(?<![\p{L}\p{N}])(?<url>https?:\/\/[^\s<>]+|iii:\/\/chat\/[\w-]+|www\.[\p{L}\p{N}-]+\.[^\s<>]+)`,
    String.raw`(?<![\p{L}\p{N}._%+-])(?<mail>[\p{L}\p{N}._%+-]+@[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)+)`,
    String.raw`(?<![\p{L}\p{N}])@(?<person>[\p{L}\p{N}_.-]+)`,
    String.raw`(?<![\p{L}\p{N}&/])#(?<channel>[\p{L}\p{N}_-]+)`,
    String.raw`(?<![\p{L}\p{N}]):(?<emoji>[a-z0-9_-]{1,32}):`,
  ].join('|'),
  'gu',
)

/** `https://example.com/a).` without the marks that end the sentence, not the address. */
export function trimUrl(url: string): string {
  let end = url.length
  while (end > 0 && `.,;:!?'"*_~`.includes(url[end - 1])) end--
  let unopened = 0
  for (let i = 0; i < end; i++) unopened += url[i] === ')' ? 1 : url[i] === '(' ? -1 : 0
  for (; unopened > 0 && url[end - 1] === ')'; unopened--) end--
  return url.slice(0, end)
}

/** Whom the `@` before `from` names, and where that name ends: the person, everyone, or nobody. */
export function whoAt(source: string, from: number, written: string, { people }: Names) {
  const word = written.replace(/[.-]+$/u, '')
  const person = namedAt(source, from, people)
  const everyone = EVERYONE.has(word.toLowerCase()) && !(person && person.length > word.length)
  return { person, everyone, end: from + (person && !everyone ? person.length : word.length) }
}

export function inline(source: string, names: Names): Inline[] {
  const out: Inline[] = []
  const text = (value: string) => {
    value.split('\n').forEach((line, i) => {
      if (i > 0) out.push({ is: 'break' })
      if (!line) return
      const last = out[out.length - 1]
      if (last?.is === 'text') last.text += line
      else out.push({ is: 'text', text: line })
    })
  }
  let at = 0
  INLINE.lastIndex = 0
  for (const found of source.matchAll(INLINE)) {
    // Marks inside a link that was cut short start before `at`.
    if (found.index < at) continue
    const g = found.groups as Record<string, string | undefined>
    text(source.slice(at, found.index))
    at = found.index + found[0].length
    if (g.code !== undefined) out.push({ is: 'code', text: g.code })
    else if (g.strong) out.push({ is: 'strong', children: inline(g.strong, names) })
    else if (g.del ?? g.wave) out.push({ is: 'del', children: inline((g.del ?? g.wave) as string, names) })
    else if (g.star ?? g.under) out.push({ is: 'em', children: inline((g.star ?? g.under) as string, names) })
    else if (g.href) out.push({ is: 'link', href: g.href, children: [{ is: 'text', text: g.label as string }] })
    else if (g.url) {
      const url = trimUrl(g.url)
      at = found.index + url.length
      const href = url.startsWith('www.') ? `https://${url}` : url
      out.push({ is: 'link', href, children: [{ is: 'text', text: url }] })
    } else if (g.mail) {
      out.push({ is: 'link', href: `mailto:${g.mail}`, children: [{ is: 'text', text: g.mail }] })
    } else if (g.person) {
      const { person, everyone, end } = whoAt(source, found.index + 1, g.person, names)
      at = end
      const written = source.slice(found.index, at)
      if (everyone) out.push({ is: 'everyone', text: written })
      else if (person) out.push({ is: 'person', name: person.name, text: written })
      else text(written)
    } else if (g.channel) {
      if (names.channels.has(g.channel.toLowerCase())) {
        out.push({ is: 'channel', name: g.channel, text: `#${g.channel}` })
      } else text(found[0])
    } else if (g.emoji) {
      // One that was taken away shows its name.
      if (names.emoji.has(g.emoji)) out.push({ is: 'emoji', name: g.emoji, text: found[0] })
      else text(found[0])
    }
  }
  text(source.slice(at))
  return out
}

export const FENCE = /^\s*(`{3,}|~{3,})\s*([\w+#.-]*)\s*$/

/** The line that closes the block of code that begins at `from`, or the end of the text. */
export function closeOf(lines: readonly string[], from: number, fence: string): number {
  const close = lines.findIndex((l, j) => j > from && l.trim().startsWith(fence) && /^[`~]+$/.test(l.trim()))
  return close < 0 ? lines.length : close
}
const ITEM = /^(\s*)(?:([-*•])|(\d{1,9})[.)])\s+(.*)$/

/** Quotes inside quotes: deeper ones are read as words, or a line of a thousand `>` would end the page. */
export const DEEPEST = 6

export function parse(source: string, names: Names, depth = 0): Block[] {
  const lines = source.replace(/\r\n?/g, '\n').split('\n')
  const blocks: Block[] = []
  let words: string[] = []
  const flush = () => {
    const text = words.join('\n').replace(/^\n+|\n+$/g, '')
    if (text) blocks.push({ is: 'text', children: inline(text, names) })
    words = []
  }
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]
    const fence = line.match(FENCE)
    if (fence) {
      const end = closeOf(lines, i, fence[1])
      flush()
      blocks.push({ is: 'code', language: fence[2], text: lines.slice(i + 1, end).join('\n') })
      i = end
      continue
    }
    if (depth < DEEPEST && /^\s*>/.test(line)) {
      let end = i
      while (end < lines.length && /^\s*>/.test(lines[end])) end++
      flush()
      const inner = lines.slice(i, end).map((l) => l.replace(/^\s*> ?/, ''))
      blocks.push({ is: 'quote', blocks: parse(inner.join('\n'), names, depth + 1) })
      i = end - 1
      continue
    }
    // A table keeps its columns.
    if (/^\s*\|.*\|\s*$/.test(line) && /^\s*\|.*\|\s*$/.test(lines[i + 1] ?? '')) {
      let end = i
      while (end < lines.length && /^\s*\|.*\|\s*$/.test(lines[end])) end++
      flush()
      blocks.push({ is: 'code', language: '', text: lines.slice(i, end).join('\n') })
      i = end - 1
      continue
    }
    const item = line.match(ITEM)
    if (item) {
      flush()
      const ordered = item[3] !== undefined
      const list: Extract<Block, { is: 'list' }> = { is: 'list', ordered, start: Number(item[3] ?? 1), items: [] }
      let end = i
      for (; end < lines.length; end++) {
        const next = lines[end].match(ITEM)
        if (!next || (next[3] !== undefined) !== ordered) break
        list.items.push({
          depth: Math.min(4, Math.floor(next[1].replace(/\t/g, '  ').length / 2)),
          children: inline(next[4], names),
        })
      }
      blocks.push(list)
      i = end - 1
      continue
    }
    const heading = line.match(/^#{1,6}\s+(.+)$/)
    if (heading) {
      flush()
      blocks.push({ is: 'heading', children: inline(heading[1], names) })
      continue
    }
    words.push(line)
  }
  flush()
  return blocks
}

/** Nothing but one to three emoji: shown large. */
export const onlyEmoji = (text: string, team?: ReadonlySet<string>) =>
  /^(?:\p{Extended_Pictographic}(?:\p{Emoji_Modifier}|\uFE0F|\u200D\p{Extended_Pictographic})*\s*|\p{Regional_Indicator}{2}\s*){1,3}$/u.test(
    // One of the team's counts as any other.
    text.trim().replace(/:([a-z0-9_-]{1,32}):/g, (all, name) => (team?.has(name) ? '🙂' : all)),
  )
