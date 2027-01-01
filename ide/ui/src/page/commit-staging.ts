/* What a commit has to stage, and how to take that back when git refuses the
   commit: a file staged by halves in a terminal, a new file and a conflict
   that was not marked as resolved are then as they were. */

import type { Host } from '@iii-dev/console-ui'
import type { CommitPlan } from './commit-conflicts'
import { READ_ONLY } from './git'
import { git, literal, run } from './git-actions'

export interface CommitStaging {
  /** The paths to `git add`. */
  stage: readonly string[]
  /** Puts back what changed in the index for the commit's files, unless the
      commit went through after all. */
  putBack(): Promise<void>
}

/** The index's entries by name, from the top of the repository. Each is git's
    tag (`H`, or `S` for a file a sparse checkout leaves out), then
    `<mode> <object> <stage>\t<name>`; a file in conflict has several. */
type IndexEntries = ReadonlyMap<string, readonly string[]>

/** null when there are too many to read. */
async function readIndex(host: Host, root: string, paths: readonly string[]): Promise<IndexEntries | null> {
  const args = [READ_ONLY, 'ls-files', '-s', '-t', '-z', '--full-name', '--', ...literal(paths)]
  const out = await run(host, root, args, 'git ls-files', 120_000)
  if (out.stdout_truncated) return null
  const entries = new Map<string, string[]>()
  for (const record of out.stdout.split('\0').filter(Boolean)) {
    const name = record.slice(record.indexOf('\t') + 1)
    const own = entries.get(name)
    if (own) own.push(record)
    else entries.set(name, [record])
  }
  return entries
}

/** Files git tracks that are a folder on disk now, with one of `paths` in it:
    staging that path takes them out of the index. null when there are too many
    changed files to read. */
async function replacedByFolder(host: Host, root: string, paths: readonly string[]): Promise<string[] | null> {
  const folders = new Set<string>()
  for (const path of paths) {
    for (let at = path.indexOf('/'); at !== -1; at = path.indexOf('/', at + 1)) folders.add(path.slice(0, at))
  }
  if (folders.size === 0) return []
  const args = [READ_ONLY, 'ls-files', '-m', '-z', '--', ...literal([...folders])]
  const out = await run(host, root, args, 'git ls-files', 120_000)
  if (out.stdout_truncated) return null
  return out.stdout.split('\0').filter((name) => folders.has(name))
}

async function headOf(host: Host, root: string): Promise<string> {
  const out = await git(host, root, [READ_ONLY, 'rev-parse', '--verify', '--quiet', 'HEAD'])
  return out.exit_code === 0 ? out.stdout.trim() : ''
}

/** `git update-index --index-info` lines that turn `now` into `before`. Only
    what differs is written: an entry written again loses its flags. */
function linesBack(before: IndexEntries, now: IndexEntries): string[] {
  const lines: string[] = []
  const back = (name: string) => {
    for (const record of before.get(name) ?? []) lines.push(record.slice(2))
  }
  for (const [name, records] of now) {
    if (records.join('\0') === before.get(name)?.join('\0')) continue
    // Mode 0 takes the name out; the object only has to have git's length.
    const object = records[0].split(' ')[2]
    lines.push(`0 ${'0'.repeat(object.length)}\t${name}`)
    back(name)
  }
  for (const name of before.keys()) if (!now.has(name)) back(name)
  return lines
}

export async function commitStaging(host: Host, root: string, plan: CommitPlan): Promise<CommitStaging> {
  if (plan.stage.length === 0) return { stage: [], putBack: async () => {} }
  const replaced = await replacedByFolder(host, root, plan.stage)
  const touched = replaced && [...plan.stage, ...replaced]
  const [prefix, before, head] = await Promise.all([
    run(host, root, [READ_ONLY, 'rev-parse', '--show-prefix'], 'git rev-parse'),
    touched && readIndex(host, root, touched),
    headOf(host, root),
  ])
  const below = prefix.stdout.replace(/\r?\n$/, '')
  const settled = (path: string) => {
    const own = before?.get(`${below}${path}`)
    return own?.length === 1 && /^H \d+ \w+ 0\t/.test(own[0])
  }
  return {
    // A commit of named paths takes a file git tracks from disk by itself.
    stage: plan.only === null ? plan.stage : plan.stage.filter((path) => !settled(path)),
    putBack: async () => {
      if ((await headOf(host, root)) !== head) return
      // Too many to read is no reason to refuse the commit, only to say so when
      // git does.
      const now = touched && before && (await readIndex(host, root, touched))
      if (before === null || now === null) throw new Error('too many files are ticked to put them back')
      const lines = linesBack(before, now)
      if (lines.length === 0) return
      const args = ['update-index', '-z', '--index-info']
      const out = await git(host, root, args, undefined, { stdin: `${lines.join('\0')}\0` })
      if (out.exit_code !== 0) throw new Error(out.stderr.trim() || 'git update-index failed')
    },
  }
}
