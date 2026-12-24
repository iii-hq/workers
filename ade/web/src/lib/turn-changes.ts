import type { IiiClient } from '@/lib/iii-client'

/**
 * How much changed in a folder between two moments, whoever changed it: Git's
 * list of changed files, each with the hash of its content. Git's counts
 * alone say nothing about a file it doesn't track yet, and change when a file
 * is only staged.
 */

type Call = IiiClient['call']

interface ChangedFile {
  /** Relative to `root`, as Git has it. */
  path: string
  /** A renamed file's old path. */
  from?: string
  /** Nothing of it is in the last commit. */
  isNew: boolean
  /** Not for a deleted file, a link or a submodule. */
  hashable: boolean
  hash: string | null
}

export interface FolderState {
  cwd: string
  root: string
  files: Map<string, ChangedFile>
  /** What the files said, by path, where that was cheap to read. */
  texts: Texts
}

/** With more changed files than this nobody can say cheaply what is new. */
const MAX_FILES = 500
/** Changed files whose text is kept, to count lines in them later. */
const MAX_READ = 10
/** An untracked link that leads nowhere is one: Git's list doesn't say. */
const MAX_UNHASHABLE = 5

async function git(
  call: Call,
  cwd: string,
  args: string[],
): Promise<{ code: number | null; stdout: string; cut: boolean }> {
  const { exit_code, stdout, stdout_truncated } = await call<{
    exit_code: number | null
    stdout: string
    stdout_truncated?: boolean
  }>('shell::exec', {
    command: 'git',
    // fsmonitor off: a repository's own config must not run a hook here.
    // A file called `[id].ts` is that file, not a pattern.
    args: [
      '--no-optional-locks',
      '--literal-pathspecs',
      '-c',
      'core.fsmonitor=false',
      ...args,
    ],
    cwd,
    timeout_ms: 15_000,
  })
  return { code: exit_code, stdout, cut: stdout_truncated === true }
}

/** `git status --porcelain=v2 -z`: names as they are, renames in two parts. */
export function parseStatusV2(stdout: string): ChangedFile[] {
  const files: ChangedFile[] = []
  const parts = stdout.split('\0')
  for (let i = 0; i < parts.length; i++) {
    const line = parts[i]
    const kind = line[0]
    if (kind === '?') {
      files.push({
        path: line.slice(2),
        isNew: true,
        hashable: !line.endsWith('/'),
        hash: null,
      })
      continue
    }
    const fields = { 1: 8, 2: 9, u: 10 }[kind]
    if (!fields) continue
    const cells = line.split(' ')
    files.push({
      path: cells.slice(fields).join(' '),
      // `hH`, the hash in the last commit, is all zeros for an added file.
      isNew: kind === '1' && /^0+$/.test(cells[6]),
      // The submodule field, and the mode on disk: 100644 or 100755.
      hashable:
        cells[2][0] === 'N' && cells[kind === 'u' ? 6 : 5].startsWith('100'),
      hash: null,
      ...(kind === '2' ? { from: parts[++i] } : {}),
    })
  }
  return files
}

/** Whether every file that has content has its hash now. */
async function hashAll(
  call: Call,
  cwd: string,
  root: string,
  files: ChangedFile[],
): Promise<boolean> {
  let rest = files.filter((file) => file.hashable)
  for (let round = 0; rest.length > 0; round++) {
    const { code, stdout } = await git(call, cwd, [
      '-C',
      root,
      'hash-object',
      '--',
      ...rest.map((file) => file.path),
    ])
    const hashes = stdout.split('\n').filter(Boolean)
    for (const [i, hash] of hashes.entries()) rest[i].hash = hash
    if (code === 0) return true
    // 128: it stopped at one it can't read, which stays without. Anything
    // else, like running out of time, won't get better.
    if (code !== 128 || round === MAX_UNHASHABLE) return false
    rest = rest.slice(hashes.length + 1)
  }
  return true
}

/** `null` stands for a text that is too long to read. */
type Texts = Map<string, string | null>

async function readTexts(
  call: Call,
  root: string,
  paths: string[],
): Promise<Texts> {
  const texts: Texts = new Map()
  if (paths.length === 0) return texts
  const { results } = await call<{
    results?: {
      success: boolean
      content?: string | null
      is_utf8?: boolean | null
      more_lines?: boolean | null
      error?: { code?: string } | null
    }[]
  }>('coder::read-file', {
    paths: paths.map((path) => ({ path: `${root}/${path}` })),
  })
  for (const [i, path] of paths.entries()) {
    const file = results?.[i]
    if (file?.more_lines || file?.error?.code === 'C218') texts.set(path, null)
    else if (file?.success && file.is_utf8 !== false)
      texts.set(path, file.content ?? '')
  }
  return texts
}

/** `null` for a folder without Git, `'too much'` when it can't be told. */
async function changedFiles(
  call: Call,
  cwd: string,
): Promise<Omit<FolderState, 'texts'> | 'too much' | null> {
  const [top, status] = await Promise.all([
    git(call, cwd, ['rev-parse', '--show-toplevel']),
    git(call, cwd, ['status', '--porcelain=v2', '-z', '--untracked-files=all']),
  ])
  if (top.code !== 0 || status.code !== 0) return null
  const root = top.stdout.trim()
  const files = parseStatusV2(status.stdout)
  if (status.cut || files.length > MAX_FILES) return 'too much'
  if (!(await hashAll(call, cwd, root, files))) return null
  return { cwd, root, files: new Map(files.map((file) => [file.path, file])) }
}

export async function readFolder(
  call: Call,
  cwd: string,
): Promise<FolderState | null> {
  const state = await changedFiles(call, cwd)
  if (!state || state === 'too much') return null
  const readable = [...state.files.values()].filter((file) => file.hash)
  const texts = await readTexts(
    call,
    state.root,
    readable.slice(0, MAX_READ).map((file) => file.path),
  ).catch((): Texts => new Map())
  return { ...state, texts }
}

/** Lines only one of the texts has. A line that moved counts for nothing. */
export function linesBetween(before: string, after: string): number {
  const counts = new Map<string, number>()
  const add = (text: string, by: number) => {
    const lines = text.split('\n')
    // The end of the last line is no line of its own.
    if (lines.at(-1) === '') lines.pop()
    for (const line of lines) counts.set(line, (counts.get(line) ?? 0) + by)
  }
  add(before, -1)
  add(after, 1)
  let total = 0
  for (const count of counts.values()) total += Math.abs(count)
  return total
}

/** Lines against the last commit, for files that were as committed before. */
async function linesSinceCommit(
  call: Call,
  { cwd, root }: Omit<FolderState, 'texts'>,
  file: ChangedFile,
): Promise<number> {
  const { stdout } = await git(call, cwd, [
    '-C',
    root,
    'diff',
    '--numstat',
    '-M',
    'HEAD',
    '--',
    file.path,
    ...(file.from ? [file.from] : []),
  ])
  let lines = 0
  for (const line of stdout.split('\n')) {
    const [added, removed] = line.split('\t')
    // A binary file has `-` for both.
    lines += (Number(added) || 0) + (Number(removed) || 0)
  }
  return lines
}

/**
 * Whether `before` and now differ by so many files or lines. Only what is
 * still changed counts: after a commit there is nothing to look at.
 */
export async function changedAtLeast(
  call: Call,
  before: FolderState,
  { files: minFiles, lines: minLines }: { files: number; lines: number },
): Promise<boolean> {
  const now = await changedFiles(call, before.cwd)
  // It could be told before the turn: this turn made it so many.
  if (now === 'too much') return true
  if (!now) return false
  const changed = [...now.files.values()].filter((file) => {
    const was = before.files.get(file.path)
    // Staged or not, moved or not: the content decides.
    return !was || was.hash !== file.hash
  })
  if (changed.length >= minFiles) return true
  if (changed.length === 0) return false
  const texts = await readTexts(
    call,
    now.root,
    changed.filter((file) => file.hash).map((file) => file.path),
  )
  let lines = 0
  for (const file of changed) {
    const was = before.files.has(file.path)
    if (!was && !file.isNew) {
      lines += await linesSinceCommit(call, now, file)
      continue
    }
    const old = was ? before.texts.get(file.path) : ''
    const text = file.hashable ? texts.get(file.path) : ''
    // A new file too long to read is long enough.
    if (!was && text === null) return true
    // Otherwise unknown, or not text: how much of it changed can't be told.
    if (typeof old === 'string' && typeof text === 'string')
      lines += linesBetween(old, text)
  }
  return lines >= minLines
}
