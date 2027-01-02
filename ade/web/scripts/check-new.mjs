#!/usr/bin/env node
/**
 * What a change adds to the linters' findings. Each linter runs on the change
 * and on the revision it is compared with, with the change's settings both
 * times: old findings stay quiet, and so do those of a rule that is new.
 * It compares numbers per file and rule, so one that is fixed hides one that
 * is added to the same file, and old ones that move to another file, when one
 * is split, look new there.
 *
 *   node scripts/check-new.mjs [--base <revision>] [--warn]
 *
 * The base is where the branch left origin/main, unless one is given.
 * `--warn` prints the same but never fails, not even when a linter does.
 */
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, mkdtempSync, realpathSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, relative } from 'node:path'
import { pathToFileURL } from 'node:url'

const root = join(import.meta.dirname, '..')
const FOLDER = 'ade/web'

const git = (...args) =>
  execFileSync('git', args, { cwd: root, maxBuffer: 1 << 30 })

/** What a linter's JSON report says, read from a run in `cwd`. */
function report(cwd, linter, args) {
  const run = spawnSync(join(root, 'node_modules/.bin', linter), args, {
    cwd,
    encoding: 'utf8',
    maxBuffer: 1 << 30,
  })
  try {
    return JSON.parse(run.stdout)
  } catch {
    throw new Error(`${linter} gave no report:\n${run.error ?? run.stderr}`)
  }
}

/** Each linter's findings in a folder, as `{ file, line, rule, message }`. */
export const linters = {
  biome: (cwd) =>
    report(cwd, 'biome', [
      'check',
      '.',
      '--reporter=json',
      '--max-diagnostics=none',
    ])
      .diagnostics.filter(({ severity }) => severity !== 'info')
      .map(({ category, location, message }) => ({
        file: location.path,
        line: location.start?.line ?? 1,
        rule: category,
        message,
      })),
  /* Our own rules. A disable comment for a rule of the design config is an
     unknown rule to this one, which ESLint reports under that rule's name. */
  rules: (cwd) =>
    report(cwd, 'eslint', [
      'src',
      `--config=${join(root, 'eslint.rules.config.mjs')}`,
      '--format=json',
      '--no-error-on-unmatched-pattern',
    ]).flatMap(({ filePath, messages }) =>
      messages
        .filter(
          ({ ruleId }) => ruleId === null || ruleId.startsWith('console/'),
        )
        .map(({ ruleId, line, message }) => ({
          file: relative(cwd, filePath),
          line: line ?? 1,
          rule: ruleId ?? 'parse',
          message,
        })),
    ),
}

const key = ({ file, rule }) => `${file}\0${rule}`

/**
 * The findings of every file and rule there are more of than `before`.
 * `renamed` maps a file's old path to its new one.
 */
export function added(before, after, renamed = new Map()) {
  const counts = new Map()
  for (const { file, rule } of before) {
    const now = key({ file: renamed.get(file) ?? file, rule })
    counts.set(now, (counts.get(now) ?? 0) + 1)
  }
  return [...Map.groupBy(after, key)]
    .map(([now, findings]) => ({ findings, before: counts.get(now) ?? 0 }))
    .filter(({ findings, before }) => findings.length > before)
}

/**
 * Those of `findings` on one of the `touched` lines (`[first, last]` each), or
 * all of them if none is: a change can cause one on a line it left alone.
 */
export function likely(findings, touched = []) {
  const on = findings.filter(({ line }) =>
    touched.some(([first, last]) => first <= line && line <= last),
  )
  return on.length > 0 ? on : findings
}

/** The lines a `git diff --unified=0` adds or changes, by file. */
export function touchedLines(diff) {
  const touched = new Map()
  let lines = []
  for (const row of diff.split('\n')) {
    if (row.startsWith('+++ b/')) {
      lines = []
      touched.set(row.slice('+++ b/'.length).replace(/\t$/, ''), lines)
    }
    const hunk = /^@@ -\S+ \+(\d+)(?:,(\d+))? @@/.exec(row)
    if (!hunk) continue
    const first = Number(hunk[1])
    const count = Number(hunk[2] ?? 1)
    if (count > 0) lines.push([first, first + count - 1])
  }
  return touched
}

/** Old path to new path, for every file moved since `base`. */
function renames(base) {
  const fields = git(
    ...['diff', '--name-status', '--diff-filter=R', '-M', '-z', '--relative'],
    base,
  )
    .toString()
    .split('\0')
  const moved = new Map()
  for (let at = 0; at + 2 < fields.length; at += 3) {
    moved.set(fields[at + 1], fields[at + 2])
  }
  return moved
}

/** One line GitHub shows at a line of a file, whatever is in it. */
export function annotation(level, { file, line }, message) {
  const text = message
    .replaceAll('%', '%25')
    .replaceAll('\r', '%0D')
    .replaceAll('\n', '%0A')
  const path = `${FOLDER}/${file}`
    .replaceAll('%', '%25')
    .replaceAll('\r', '%0D')
    .replaceAll('\n', '%0A')
    .replaceAll(':', '%3A')
    .replaceAll(',', '%2C')
  return `::${level} file=${path},line=${Math.max(line, 1)}::${text}`
}

function show(level, finding) {
  const { file, line, rule, message } = finding
  console.log(
    process.env.GITHUB_ACTIONS
      ? annotation(level, finding, `${rule}: ${message}`)
      : `  ${file}:${line}  ${message}`,
  )
}

/** Runs `compare`; if it throws, says so, and that counts as not clean. */
function tried(what, level, compare) {
  try {
    return compare()
  } catch (error) {
    console.log(`${what} could not be compared:\n${error.message}`)
    if (process.env.GITHUB_ACTIONS) {
      console.log(`::${level}::${what} could not be compared, see the log.`)
    }
    return false
  }
}

function compareWith(base, level) {
  // The real path: ESLint names files by it.
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'ade-web-base-')))
  try {
    execFileSync('tar', ['-x', '-C', dir], {
      // Packs the folder git runs in, which is this one.
      input: git('archive', base),
    })
    copyFileSync(join(root, 'biome.json'), join(dir, 'biome.json'))
    const moved = renames(base)
    const touched = touchedLines(
      git(
        ...['-c', 'core.quotePath=false', 'diff', '--unified=0', '-M'],
        ...['--no-ext-diff', '--src-prefix=a/', '--dst-prefix=b/'],
        ...['--relative', base],
      ).toString(),
    )
    const clean = Object.entries(linters).map(([name, findingsIn]) =>
      tried(name, level, () => {
        const more = added(findingsIn(dir), findingsIn(root), moved)
        if (more.length === 0) console.log(`${name}: nothing new.`)
        for (const { findings, before } of more) {
          const [{ file, rule }] = findings
          console.log(`${file}  ${rule}: ${findings.length}, before: ${before}`)
          for (const finding of likely(findings, touched.get(file))) {
            show(level, finding)
          }
        }
        return more.length === 0
      }),
    )
    return !clean.includes(false)
  } finally {
    rmSync(dir, { recursive: true })
  }
}

function main(args) {
  const warns = args.includes('--warn')
  const level = warns ? 'warning' : 'error'
  const given = args.indexOf('--base')
  const clean = tried('The console', level, () => {
    const base = git(
      ...(given < 0
        ? ['merge-base', 'origin/main', 'HEAD']
        : ['rev-parse', '--verify', `${args[given + 1]}^{commit}`]),
    )
    return compareWith(base.toString().trim(), level)
  })
  if (clean) return
  console.log('See ade/web/AGENTS.md.')
  if (!warns) process.exitCode = 1
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  main(process.argv.slice(2))
}
