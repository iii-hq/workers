/* The worker's protected paths (`code.non_accessible_globs`, e.g. `.env`,
   keys): listed in the explorer but never read or written, by agents or by
   the IDE. A read of one fails exactly like a missing file (C211 folds the
   two so a path never leaks), so the page tells them apart by the globs
   `coder::info` reports. */

const SPECIAL = /[.+*?^${}()|[\]\\]/g

/** A glob as the worker matches it (the `globset` crate): `**` any run of
    folders, none included, `*` anything and `?` one character, both across
    folders too, `[a-z]` and `[!a-z]` one of or none of these, `{a,b}` either. */
export function globToRegExp(glob: string): RegExp {
  let source = ''
  let depth = 0
  for (let i = 0; i < glob.length; i += 1) {
    const char = glob[i]
    const set = char === '[' ? /^\[([!^]?)(\]?[^\]]*)\]/.exec(glob.slice(i)) : null
    if (set !== null) {
      source += `[${set[1] ? '^' : ''}${set[2].replace(/[\\\][^]/g, '\\$&')}]`
      i += set[0].length - 1
    } else if (char === '*') {
      const before = i === 0 ? '/' : glob[i - 1]
      const isFirst = before === '/' || (depth > 0 && '{,'.includes(before))
      const isFolders = isFirst && glob.startsWith('**/', i)
      source += isFolders ? '(?:.*/)?' : '.*'
      if (isFolders) i += 2
      else while (glob[i + 1] === '*') i += 1
    } else if (char === '?') {
      source += '.'
    } else if (char === '{') {
      depth += 1
      source += '(?:'
    } else if (char === '}' && depth > 0) {
      depth -= 1
      source += ')'
    } else if (char === ',' && depth > 0) {
      source += '|'
    } else if (char === '\\' && i + 1 < glob.length) {
      i += 1
      source += glob[i].replace(SPECIAL, '\\$&')
    } else {
      source += char.replace(SPECIAL, '\\$&')
    }
  }
  return new RegExp(`^${source}${')'.repeat(depth)}$`, 's')
}

/** The path as the worker matches it: relative to the first base path
    holding it, else (unjailed, outside every base path) the absolute path
    without its leading slash. */
export function workerRelative(abs: string, basePaths: readonly string[]): string {
  for (const base of basePaths) {
    const prefix = base.endsWith('/') ? base : `${base}/`
    if (abs.startsWith(prefix)) return abs.slice(prefix.length)
  }
  return abs.replace(/^\/+/, '')
}

/** Whether a file of the IDE's folder `root` (by its path below it) is one
    of the protected ones, matched the way the worker matches it. */
export function isProtectedPath(
  rel: string | null,
  globs: readonly string[],
  root: string | null,
  basePaths: readonly string[],
): boolean {
  if (rel === null || rel === '' || root === null || globs.length === 0) return false
  const path = workerRelative(root.endsWith('/') ? `${root}${rel}` : `${root}/${rel}`, basePaths)
  return path !== '' && globs.some((glob) => globToRegExp(glob).test(path))
}
