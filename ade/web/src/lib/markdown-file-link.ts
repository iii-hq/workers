import { type FileMentionRef, normalizeLineRange } from './file-mention-token'

/** Recognize file-like basenames while avoiding extensionless application routes. */
export function fileShaped(path: string): boolean {
  const basename = path.slice(path.lastIndexOf('/') + 1)
  return (
    /\.[\w-]+$/.test(basename) ||
    /^(?:README|LICENSE|COPYING|NOTICE|Dockerfile|Containerfile|Makefile|Justfile|Procfile)$/i.test(
      basename,
    )
  )
}

/** Parse syntax before decoding so %23, %3F and %3A remain filename bytes. */
export function parseMarkdownFileLink(href: string): FileMentionRef | null {
  if (!href || href.trim() !== href || href.includes('?')) return null
  let destination = href
  let explicit = false
  if (/^file:\/\//i.test(destination)) {
    const local = destination.match(/^file:\/\/(?:localhost)?(\/.*)$/i)
    if (!local) return null
    destination = local[1]
    explicit = true
  }
  if (/^[a-z][a-z\d+.-]*:\/\//i.test(destination)) return null
  const hash = destination.indexOf('#')
  const fragment = hash < 0 ? '' : destination.slice(hash + 1)
  let encoded = hash < 0 ? destination : destination.slice(0, hash)
  const suffix = encoded.match(/:(\d+)(?:(?:[-–](\d+))|:(\d+))?$/)
  if (suffix) encoded = encoded.slice(0, suffix.index)
  // Reject schemes and unsupported coordinate formats before decoding.
  if (encoded.includes(':')) return null
  const position = fragment
    ? fragment.match(/^L(\d+)(?:[-–]L?(\d+))?$/)
    : suffix
  if (
    (hash >= 0 && !fragment) ||
    (fragment && !position) ||
    (suffix && fragment)
  )
    return null
  let path: string
  try {
    path = decodeURIComponent(encoded)
  } catch {
    return null
  }
  if (
    !path ||
    path.includes('\\') ||
    path.startsWith('//') ||
    path.endsWith('/') ||
    /^[a-z][a-z\d+.-]*:/i.test(path) ||
    Array.from(path).some(
      (char) => char.charCodeAt(0) < 32 || char.charCodeAt(0) === 127,
    )
  )
    return null
  const basename = path.slice(path.lastIndexOf('/') + 1)
  if (!basename || basename === '.' || basename === '..') return null
  if (!explicit && !(position && path.includes('/')) && !fileShaped(path))
    return null
  if (!position) return { path }
  const from = Number(position[1])
  const to = Number(position[2] ?? position[1])
  const column = suffix?.[3] ? Number(suffix[3]) : undefined
  if (
    !Number.isSafeInteger(from) ||
    !Number.isSafeInteger(to) ||
    from < 1 ||
    to < 1 ||
    (column !== undefined && (!Number.isSafeInteger(column) || column < 1))
  )
    return null
  return {
    path,
    range: normalizeLineRange(from, to),
    ...(column ? { column } : {}),
  }
}

/** Where a machine keeps files: an absolute path elsewhere can be a web route. */
const LOCAL_ROOT_RE =
  /^\/(?:Users|home|root|tmp|private|var|opt|etc|usr|srv|mnt|workspaces?|Volumes)\/[^/]/

/** What ends in a slash too: dates, addresses, `[a-z]+/`, `s/a/b/`. */
const NO_FOLDER_RE = [
  /^[\d./-]+$/,
  /^localhost\//i,
  // The first part of an address: `docs.rs/tokio/`, `example.com/a/`.
  /^[\w-]+(?:\.[\w-]+)+\//,
  /[+*^$|]|\[\w-\w/,
  /^(?:s|y|tr)\/.*\/.*\/$/,
]

/**
 * A local folder: `src/webhooks/`, `file:///srv/app/`, or an absolute path
 * where files are kept (`/home/ana/orchard`, with or without a last slash).
 * The path comes back with its last slash. Without an extension it can be a
 * file too (`/home/ana/orchard/Gemfile`): the IDE finds out and opens it as one.
 */
export function parseMarkdownFolderLink(href: string): FileMentionRef | null {
  if (href.trim() !== href || /[?#\\]/.test(href)) return null
  const local = href.replace(/^file:\/\/(?:localhost)?(?=\/)/i, '')
  // Another scheme, another host, or the shell's home, which nothing here knows.
  if (local.includes(':') || local.includes('//') || local.startsWith('~'))
    return null
  // An absolute path is a folder only where files are kept: `/workers/` and
  // `/api/users/` are routes, `/abc/` can be a regular expression.
  if (local.startsWith('/') && !LOCAL_ROOT_RE.test(local) && local === href)
    return null
  if (!local.endsWith('/') && (!local.startsWith('/') || fileShaped(local)))
    return null
  if (!local.startsWith('/') && NO_FOLDER_RE.some((re) => re.test(local)))
    return null
  let path: string
  try {
    path = decodeURIComponent(local)
  } catch {
    return null
  }
  // `/`, `./` and `../../` name no folder.
  if (path.includes('//') || !/[^./]/.test(path)) return null
  const control = Array.from(path).some(
    (char) => char.charCodeAt(0) < 32 || char.charCodeAt(0) === 127,
  )
  return control ? null : { path: path.endsWith('/') ? path : `${path}/` }
}

/** File-looking invalid links must not silently become web navigation. */
export function markdownFileLinkError(href: string): string | null {
  if (parseMarkdownFileLink(href) || parseMarkdownFolderLink(href)) return null
  if (/^(?:file:|[a-z]:[\\/])/i.test(href)) {
    return 'Unsupported file URL or Windows path. Use a local Unix path; remote file hosts are not supported.'
  }
  if (/^[a-z][a-z\d+.-]*:/i.test(href) && !fileShaped(href.split(':')[0]))
    return null
  if (href.startsWith('//') || href.startsWith('#')) return null
  if (
    fileShaped(href.split(/[?#:]/)[0]) &&
    (/[#:%]/.test(href) || href.includes('\\'))
  ) {
    return 'Invalid file reference. Use path#L10, path#L10-L20 or path:10:5; line and column numbers must be positive integers.'
  }
  return null
}
