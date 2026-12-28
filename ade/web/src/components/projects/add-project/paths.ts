/**
 * Paths as they are typed into the folder field.
 *
 * Taken from T3 Code (packages/shared/src/path.ts and
 * packages/client-runtime/src/state/projects.ts at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: a project has several folders, and only the paths of the engine's own
 * computer are read.
 */

export function isWindowsDrivePath(value: string): boolean {
  return /^[a-zA-Z]:([/\\]|$)/.test(value)
}

function isUncPath(value: string): boolean {
  return value.startsWith('\\\\')
}

function isWindowsAbsolutePath(value: string): boolean {
  return isUncPath(value) || isWindowsDrivePath(value)
}

export function isExplicitRelativePath(value: string): boolean {
  return (
    value === '.' ||
    value === '..' ||
    value.startsWith('./') ||
    value.startsWith('../') ||
    value.startsWith('.\\') ||
    value.startsWith('..\\')
  )
}

export { isExplicitRelativePath as isExplicitRelativeProjectPath }

function isAbsolutePath(value: string): boolean {
  return value.startsWith('/') || isWindowsAbsolutePath(value)
}

/** The engine's computer expands `~/`. */
export function isHostPath(value: string): boolean {
  return (
    isAbsolutePath(value) || value.startsWith('~/') || value.startsWith('~\\')
  )
}

function isRootPath(value: string): boolean {
  // Bare C: means the current directory on C, not its root; require the drive separator.
  return value === '/' || value === '\\' || /^[a-zA-Z]:[/\\]$/.test(value)
}

function trimTrailingPathSeparators(value: string): string {
  if (value.length === 0 || isRootPath(value) || /^[a-zA-Z]:$/.test(value)) {
    return value
  }
  const trimmed = value.startsWith('/')
    ? value.replace(/\/+$/g, '')
    : value.replace(/[\\/]+$/g, '')
  if (trimmed.length === 0) return value
  return /^[a-zA-Z]:$/.test(trimmed) ? `${trimmed}\\` : trimmed
}

export function normalizeProjectPathForDispatch(value: string): string {
  return trimTrailingPathSeparators(value.trim())
}

function normalizeProjectPathForComparison(value: string): string {
  const normalized = normalizeProjectPathForDispatch(value)
  if (isWindowsDrivePath(normalized) || isUncPath(normalized)) {
    return normalized.replaceAll('/', '\\').toLowerCase()
  }
  return normalized
}

const isWindowsPlatform = (platform: string): boolean =>
  /^win(dows)?/i.test(platform)

export const collapsePosixRoot = (value: string, platform: string): string =>
  isWindowsPlatform(platform) ? value : value.replace(/^\/{2,}/, '/')

function getAbsolutePathKind(value: string): 'unix' | 'windows' | null {
  if (isWindowsDrivePath(value) || isUncPath(value)) return 'windows'
  if (value.startsWith('/')) return 'unix'
  return null
}

function preferredPathSeparator(value: string): '/' | '\\' {
  const absolutePathKind = getAbsolutePathKind(value)
  if (absolutePathKind === 'windows') return '\\'
  if (absolutePathKind === 'unix') return '/'
  return value.includes('\\') ? '\\' : '/'
}

export function hasTrailingPathSeparator(value: string): boolean {
  return (getAbsolutePathKind(value) === 'unix' ? /\/$/ : /[\\/]$/).test(value)
}

function splitPathSegments(value: string, separator: '/' | '\\'): string[] {
  return value.split(separator === '/' ? /\/+/ : /[\\/]+/).filter(Boolean)
}

function getLastPathSeparatorIndex(value: string): number {
  if (getAbsolutePathKind(value) === 'unix') return value.lastIndexOf('/')
  return Math.max(value.lastIndexOf('/'), value.lastIndexOf('\\'))
}

function splitAbsolutePath(value: string): {
  root: string
  separator: '/' | '\\'
  segments: string[]
} | null {
  if (isWindowsDrivePath(value)) {
    const root = `${value.slice(0, 2)}\\`
    const segments = splitPathSegments(value.slice(root.length), '\\')
    return { root, separator: '\\', segments }
  }
  if (isUncPath(value)) {
    const [server, share, ...segments] = splitPathSegments(value, '\\')
    if (!server || !share) return null
    return { root: `\\\\${server}\\${share}\\`, separator: '\\', segments }
  }
  if (value.startsWith('/')) {
    return {
      root: '/',
      separator: '/',
      segments: splitPathSegments(value.slice(1), '/'),
    }
  }
  return null
}

export function isFilesystemBrowseQuery(value: string, platform = ''): boolean {
  return (
    value.startsWith('./') ||
    value.startsWith('../') ||
    value.startsWith('.\\') ||
    value.startsWith('..\\') ||
    value.startsWith('/') ||
    value.startsWith('~/') ||
    (isWindowsPlatform(platform) && isWindowsAbsolutePath(value))
  )
}

export function isUnsupportedWindowsProjectPath(
  value: string,
  platform: string,
): boolean {
  return isWindowsAbsolutePath(value) && !isWindowsPlatform(platform)
}

export function resolveProjectPathForDispatch(
  value: string,
  cwd: string | null | undefined,
  platform: string,
): string {
  const trimmedValue = collapsePosixRoot(value.trim(), platform)
  const relativeTo = isExplicitRelativePath(trimmedValue) ? cwd : null
  // The engine's computer expands `~/`, so it is a root of its own, and `..` cannot leave it here.
  const base =
    !relativeTo && trimmedValue.startsWith('~/')
      ? {
          root: '~/',
          separator: '/' as const,
          segments: splitPathSegments(trimmedValue.slice(2), '/'),
        }
      : splitAbsolutePath(
          normalizeProjectPathForDispatch(relativeTo || trimmedValue),
        )
  if (!base) return normalizeProjectPathForDispatch(trimmedValue)
  const segments = relativeTo
    ? [...base.segments, ...splitPathSegments(trimmedValue, base.separator)]
    : base.segments
  if (
    !relativeTo &&
    !segments.some((segment) => segment === '.' || segment === '..')
  ) {
    return normalizeProjectPathForDispatch(trimmedValue)
  }

  const nextSegments: string[] = []
  for (const segment of segments) {
    if (segment === '.') continue
    if (segment === '..') {
      // `~/..` is the home folder's parent, which only that computer knows; keep it.
      const last = nextSegments.at(-1)
      if (base.root === '~/' && (last === undefined || last === '..'))
        nextSegments.push(segment)
      else nextSegments.pop()
      continue
    }
    nextSegments.push(segment)
  }

  return normalizeProjectPathForDispatch(
    `${base.root}${nextSegments.join(base.separator)}`,
  )
}

/** iii: a project has several folders, and `path` is one of them. */
export function findProjectByPath<T extends { folders: readonly string[] }>(
  projects: readonly T[],
  candidatePath: string,
): T | undefined {
  const normalizedCandidate = normalizeProjectPathForComparison(candidatePath)
  if (normalizedCandidate.length === 0) return undefined
  return projects.find((project) =>
    project.folders.some(
      (folder) =>
        normalizeProjectPathForComparison(folder) === normalizedCandidate,
    ),
  )
}

export function inferProjectTitleFromPath(value: string): string {
  const normalized = normalizeProjectPathForDispatch(value)
  const absolutePath = splitAbsolutePath(normalized)
  if (absolutePath) {
    return (
      absolutePath.segments.at(-1) ??
      (isUncPath(normalized)
        ? splitPathSegments(absolutePath.root, '\\').at(-1)
        : undefined) ??
      normalized
    )
  }
  return normalized.split(/[/\\]/).filter(Boolean).at(-1) ?? normalized
}

export function appendBrowsePathSegment(
  currentPath: string,
  segment: string,
): string {
  const separator = preferredPathSeparator(currentPath)
  return `${getBrowseDirectoryPath(currentPath)}${segment}${separator}`
}

export function getBrowseLeafPathSegment(currentPath: string): string {
  return currentPath.slice(getLastPathSeparatorIndex(currentPath) + 1)
}

export function getBrowseDirectoryPath(currentPath: string): string {
  if (hasTrailingPathSeparator(currentPath)) return currentPath
  const lastSeparatorIndex = getLastPathSeparatorIndex(currentPath)
  return lastSeparatorIndex < 0
    ? currentPath
    : currentPath.slice(0, lastSeparatorIndex + 1)
}

export function ensureBrowseDirectoryPath(currentPath: string): string {
  const trimmed = currentPath.trim()
  if (trimmed.length === 0 || hasTrailingPathSeparator(trimmed)) return trimmed
  return `${trimmed}${preferredPathSeparator(trimmed)}`
}

export function getBrowseParentPath(currentPath: string): string | null {
  const trimmed = normalizeProjectPathForDispatch(currentPath)
  const absolutePath = splitAbsolutePath(trimmed)
  if (absolutePath) {
    if (absolutePath.segments.length === 0) return null
    if (absolutePath.segments.length === 1) return absolutePath.root
    const parentSegments = absolutePath.segments
      .slice(0, -1)
      .join(absolutePath.separator)
    return `${absolutePath.root}${parentSegments}${absolutePath.separator}`
  }
  const lastSeparatorIndex = getLastPathSeparatorIndex(trimmed)
  if (lastSeparatorIndex < 0) return null
  return trimmed.slice(0, lastSeparatorIndex + 1)
}

export function canNavigateUp(currentPath: string): boolean {
  return (
    hasTrailingPathSeparator(currentPath) &&
    getBrowseParentPath(currentPath) !== null
  )
}

// Finder and Explorer copy a path ready for a shell: `'/a b'`, `/a\'s\ b`, or `"C:\a b"`.
// Explorer's `"C:\"` ends in a backslash, so Windows paths are matched before shell escapes are.
const QUOTED_PATH_AT_END =
  /(?:'((?:[^']|'\\'')+)'|"([a-zA-Z]:[^"]*|\\\\[^"]*)"|"((?:[^"\\]|\\[\s\S])+)")\s*$/
const SHELL_ESCAPE = /\\([\s'"\\()[\]{}<>|&;$`!*?#~^=,])/g
// Inside POSIX double quotes a backslash only escapes these; `"\q"` keeps its backslash.
const DOUBLE_QUOTED_ESCAPE = /\\(["\\$`])/g

// The field only browses `~/` home paths, so a pasted `~\` path is not a replacement.
function isPastedFolderPath(value: string): boolean {
  return isAbsolutePath(value) || value.startsWith('~/')
}

/**
 * What a folder box holds after a change. A full path pasted into it replaces the box, even after
 * the text already there, because `~/'/a b'` would create that nested folder.
 */
export function resolvePastedPath(previous: string, next: string): string {
  const isTyping = next.startsWith(previous)
    ? next.length === previous.length + 1
    : previous.startsWith(next)
  if (isTyping) return next

  const match = QUOTED_PATH_AT_END.exec(next)
  // Text before the quote that wasn't in the box is a search, not a folder to paste after.
  if (match && previous.startsWith(next.slice(0, match.index).trimEnd())) {
    const quoted =
      match[1]?.replaceAll("'\\''", "'") ??
      match[2] ??
      match[3]?.replace(DOUBLE_QUOTED_ESCAPE, '$1') ??
      ''
    if (isPastedFolderPath(quoted)) return quoted
  }

  // Without a trailing separator, `/a` then `/a/b` is a longer path, not one pasted after a folder.
  const afterFolder = /[/\\]$/.test(previous) && next.startsWith(previous)
  const path = afterFolder ? next.slice(previous.length) : next
  if (!isPastedFolderPath(path)) return next
  // `\` separates folders in Windows paths, so it only escapes in `/` and `~/` paths.
  if (isWindowsAbsolutePath(path)) return path
  return path.replace(SHELL_ESCAPE, '$1')
}

// Latin letters NFKD leaves whole (ł, ø, ß).
const LATIN_FOLDS: Record<string, string> = {
  Đ: 'D',
  đ: 'd',
  Ð: 'D',
  ð: 'd',
  ß: 'ss',
  ẞ: 'SS',
  Ł: 'L',
  ł: 'l',
  Ø: 'O',
  ø: 'o',
  Æ: 'AE',
  æ: 'ae',
  Œ: 'OE',
  œ: 'oe',
  Þ: 'TH',
  þ: 'th',
  Ħ: 'H',
  ħ: 'h',
  ı: 'i',
  ĸ: 'q',
  Ŋ: 'N',
  ŋ: 'n',
  Ŧ: 'T',
  ŧ: 't',
}
const LATIN_FOLD_PATTERN = new RegExp(
  `[${Object.keys(LATIN_FOLDS).join('')}]`,
  'g',
)

/** Folds accented Latin letters to ASCII ("tìm" -> "tim"); other scripts pass through. */
function foldLatinDiacritics(text: string): string {
  return text
    .replace(LATIN_FOLD_PATTERN, (letter) => LATIN_FOLDS[letter] ?? letter)
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
}

/** Lowercase, accents on Latin letters folded: "é" is found by typing "e". */
export function foldSearchText(text: string): string {
  return text
    .toLowerCase()
    .normalize('NFC')
    .replace(/\p{Script=Latin}\p{M}*/gu, (letter) =>
      foldLatinDiacritics(letter),
    )
    .replace(/ς/g, 'σ')
}

/** The plain folder a new project gets; the ide worker names it, this is the preview. */
export function newProjectFolderName(name: string): string {
  const slug = foldLatinDiacritics(name)
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+/, '')
    .slice(0, 64)
    .replace(/-+$/, '')
  return slug.length === 0 ? 'project' : slug
}
