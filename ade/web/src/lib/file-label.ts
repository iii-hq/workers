import { isKnownName } from './inline-code-kind'

/** Names so many folders have that they say nothing without theirs. */
const EVERYWHERE =
  /^(?:index|mod|main|lib|page|route|layout|types|utils|README|package|Cargo|__init__|SKILL|iii\.worker)(?:\.\w+)+$/i

/** What a line, a range or an anchor adds to a path. */
const POSITION = /(?::\d.*|#L\d.*)$/

/** What may name a file: a mention, inline code, a word. A path in the first
 *  two can have spaces and brackets in it. The limit keeps a line of many
 *  openings without an end quick to read. */
const NAMED = /#file\(([^)\n]{1,1000})\)|`([^`\n]{1,1000})`|[\w@.~+/-]+/g

const last = (path: string, count: number) =>
  path.split('/').slice(-count).join('/')

/**
 * The names a text uses for more than one file, one per line: `foo.ts` where
 * it speaks of `old/foo.ts` and `new/foo.ts`, and `a/foo.ts` too where even
 * the folders are called the same.
 */
export function sharedNames(source: string): string {
  if (!source.includes('/')) return ''
  const files = new Map<string, Set<string>>()
  for (const [word, mention, code] of source.matchAll(NAMED)) {
    const written = mention?.trim() ?? code ?? word
    if (!written.includes('/')) continue
    const path = written
      .replace(POSITION, '')
      .replace(/^\.?\//, '')
      .replace(mention ? /\/$/ : /\.$/, '')
    // A mention is a file or a folder; other words have to look like a file.
    const name = last(path, 1)
    if (!mention && !name.includes('.') && !isKnownName(name)) continue
    for (const name of new Set([last(path, 1), last(path, 2)])) {
      const paths = files.get(name) ?? new Set()
      files.set(name, paths.add(path))
    }
  }
  const shared: string[] = []
  for (const [name, paths] of files) {
    const [longest, ...others] = [...paths].sort((a, b) => b.length - a.length)
    // `src/a.ts` and `/repo/src/a.ts` are most likely one file.
    if (others.some((path) => !longest.endsWith(`/${path}`))) shared.push(name)
  }
  return shared.join('\n')
}

/**
 * How a file or a folder is called in a sentence: `timeline.ts`,
 * `chat/index.ts`, `components`, `greet.ts:12`, and what of its path that
 * leaves out on either side.
 */
export function shortName(
  text: string,
  shared = '',
): { before: string; name: string; after: string } {
  const after = text.length > 1 && text.endsWith('/') ? '/' : ''
  const path = text.slice(0, text.length - after.length)
  const bare = path.replace(POSITION, '')
  const taken = shared.split('\n')
  let parts = 1
  // `./install.sh` is a command: without its dot it is another one.
  if (/^\.\.?\/[^/]+$/.test(bare)) parts = 2
  else if (EVERYWHERE.test(last(bare, 1)) || taken.includes(last(bare, 1)))
    parts = taken.includes(last(bare, 2)) ? Number.POSITIVE_INFINITY : 2
  const name =
    (parts === Number.POSITIVE_INFINITY ? bare : last(bare, parts)) +
    path.slice(bare.length)
  return { before: path.slice(0, path.length - name.length), name, after }
}
