/**
 * The names a rename, a copy or a new folder may give. They only help while a person types: the worker checks the key
 * again (`validate_key`) and never writes over a file that is there.
 */

const MOST_BYTES = 1024

const bytesOf = (s: string) => encodeURIComponent(s).replace(/%[0-9A-F]{2}/g, '.').length

/** "report.pdf" as ["report", ".pdf"], "archive.tar.gz" as ["archive", ".tar.gz"], ".env" as [".env", ""]. */
export function parts(name: string): [base: string, ending: string] {
  const tar = name.lastIndexOf('.tar.')
  if (tar > 0 && tar + 5 < name.length) return [name.slice(0, tar), name.slice(tar)]
  const at = name.lastIndexOf('.')
  return at > 0 ? [name.slice(0, at), name.slice(at)] : [name, '']
}

/** "report-copy.pdf", else "report-copy-2.pdf", -3… */
export function copyName(name: string, taken: (name: string) => boolean): string {
  const [base, ending] = parts(name)
  let out = `${base}-copy${ending}`
  for (let n = 2; taken(out); n++) out = `${base}-copy-${n}${ending}`
  return out
}

/** Why `typed` can't be a name in the folder `prefix`; null when it can. */
export function wrongWith(typed: string, prefix: string, taken: (name: string) => boolean): string | null {
  const name = typed.trim()
  if (!name) return 'Give it a name.'
  if (name.includes('/')) return 'A name can’t contain “/”.'
  // biome-ignore lint/suspicious/noControlCharactersInRegex: those are the characters it refuses.
  if (/[\\\u0000-\u001f\u007f]/.test(name)) return 'A name can’t contain “\\” or control characters.'
  if (/^(\.|%2e){1,2}$/i.test(name)) return 'A name can’t be “.” or “..”.'
  if (bytesOf(prefix + name) >= MOST_BYTES) return 'This name is too long for the bucket.'
  if (!prefix && name.toLowerCase() === '.iii-storage')
    return '“.iii-storage” at the top of a bucket is kept for the engine’s storage.'
  if (taken(name)) return `There’s already a “${name}” in this folder.`
  return null
}
