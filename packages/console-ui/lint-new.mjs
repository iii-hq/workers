#!/usr/bin/env node
/**
 * What a change adds to the findings of the `new` rules in worker pages; all
 * others fail the page's own build. Both sides are read with the rules of
 * today, so old findings stay quiet, and so do those of a rule that is new.
 *
 *   node packages/console-ui/lint-new.mjs [--base <revision>] [--warn]
 *
 * What isn't committed counts too. The base is where the branch left origin/main, unless
 * one is given. `--warn` prints the same and fails only for a page that the
 * base doesn't have: that one has nothing old to excuse.
 */

import { execFileSync } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { lintWorkerUi } from './lint-worker-ui.mjs'

const git = (...args) => execFileSync('git', args, { maxBuffer: 1 << 30, stdio: ['ignore', 'pipe', 'ignore'] })

/**
 * The findings a page has more of than before, as `{ rule, before, findings }`.
 * Counted over the whole page, so code can move between its files. Which one
 * is new can't be told: those of every file that got more are listed.
 */
export function added(before, after) {
  const files = (findings, rule) => Map.groupBy(findings.filter((f) => f.rule === rule), (f) => f.file)
  return [...new Set(after.map((f) => f.rule))].flatMap((rule) => {
    const was = files(before, rule)
    const now = files(after, rule)
    const total = (map) => [...map.values()].reduce((sum, list) => sum + list.length, 0)
    if (total(now) <= total(was)) return []
    const findings = [...now].filter(([file, list]) => list.length > (was.get(file)?.length ?? 0)).flatMap(([, list]) => list)
    return [{ rule, before: total(was), after: total(now), findings }]
  })
}

/** Worker → what it was called at `base`, for pages that moved as a whole: their package.json did. */
function renamed(base) {
  const paths = git('diff', '-z', '-M', '--diff-filter=R', '--name-status', base, '--', ':(glob)*/ui/**').toString().split('\0')
  const names = new Map()
  for (let i = 0; i + 2 < paths.length; i += 3) if (paths[i + 2].endsWith('/ui/package.json')) names.set(paths[i + 2].split('/')[0], paths[i + 1].split('/')[0])
  return names
}

/** `[{ worker, isNew, rule, before, after, findings }]` for the pages changed since the revision `base`. Changes to the repo root. */
export function newFindings(base) {
  process.chdir(git('rev-parse', '--show-toplevel').toString().trim())
  const pages = ['-z', '--', ':(glob)*/ui/**']
  const changed = [git('diff', '--name-only', base, ...pages), git('ls-files', '--others', '--exclude-standard', ...pages)].join('').split('\0')
  const workers = [...new Set(changed.filter(Boolean).map((path) => path.split('/')[0]))].filter((worker) => existsSync(join(worker, 'ui/package.json')))
  const cameFrom = renamed(base)
  const dir = mkdtempSync(join(tmpdir(), 'worker-pages-'))
  try {
    return workers.flatMap((worker) => {
      const old = [worker, cameFrom.get(worker)].find((name) => name && git('ls-tree', base, `${name}/ui/`).length > 0)
      const isNew = !old
      if (old) execFileSync('tar', ['-x', '-C', dir], { input: git('archive', base, `${old}/ui`) })
      const was = old ? lintWorkerUi({ root: join(dir, old, 'ui') }).noted : []
      return added(was, lintWorkerUi({ root: join(worker, 'ui') }).noted).map((more) => ({ worker, isNew, ...more }))
    })
  } finally {
    rmSync(dir, { recursive: true })
  }
}

function main(args) {
  const given = args.indexOf('--base')
  let base
  try {
    base = git(...(given < 0 ? ['merge-base', 'origin/main', 'HEAD'] : ['rev-parse', '--verify', `${args[given + 1]}^{commit}`])).toString().trim()
  } catch {
    console.error(given < 0 ? 'There is no origin/main here to compare with: name one with --base <revision>.' : `${args[given + 1]} is no revision of this repository.`)
    process.exitCode = 2
    return
  }
  const warn = args.includes('--warn')
  const more = newFindings(base)
  for (const { worker, isNew, rule, before, after, findings } of more) {
    const level = warn && !isNew ? 'warning' : 'error'
    console.log(`${worker}/ui  ${rule}: ${after}, ${isNew ? 'and the page is new' : `before: ${before}`}`)
    for (const { file, line, excerpt, hint } of findings) {
      console.log(`  ${worker}/ui/${file}:${line}  ${excerpt}`)
      if (process.env.GITHUB_ACTIONS) console.log(`::${level} file=${worker}/ui/${file},line=${line}::${rule}: ${hint}`)
    }
  }
  console.log(more.length ? 'See ade/skills/injectable-ui.md, Lint.' : 'Worker pages: nothing new.')
  if (more.some(({ isNew }) => isNew || !warn)) process.exitCode = 1
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) main(process.argv.slice(2))
