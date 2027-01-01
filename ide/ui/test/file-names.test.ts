/* Verbs that act on some files, against a real git: a name with brackets,
   like a Next.js route's, names that one file and no other. Outside `src`
   because it drives git through node APIs (see git-host.ts). */

import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { gitDiscard, gitLocalPatch, gitStashPush, gitUnstage } from '../src/page/git-actions'
import { gitDescribeChanges } from '../src/page/git-log'
import { env, host, setAfterGit, sh } from './git-host'

let dir: string
let repo: string

const both = (content: string) => {
  for (const file of ['[id].ts', 'i.ts']) writeFileSync(join(repo, file), content)
}
const contents = () => ['[id].ts', 'i.ts'].map((file) => readFileSync(join(repo, file), 'utf8'))

beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-names-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  setAfterGit(null)
  repo = join(dir, 'repo')
  mkdirSync(repo)
  sh(dir, 'init', '-q', '-b', 'main', repo)
  both('base\n')
  sh(repo, 'add', '.')
  sh(repo, 'commit', '-q', '-m', 'base')
  both('mine\n')
})

afterEach(() => rmSync(dir, { recursive: true, force: true }))

it('rolls back only the file it was asked to', async () => {
  const results = await gitDiscard(host, repo, [{ path: '[id].ts', status: 'modified', staged: false }])
  expect(results).toEqual([{ path: '[id].ts', error: null }])
  expect(contents()).toEqual(['base\n', 'mine\n'])
})

it('stashes only the file it was asked to', async () => {
  await gitStashPush(host, repo, { message: '', includeUntracked: false, paths: ['[id].ts'] })
  expect(contents()).toEqual(['base\n', 'mine\n'])
  expect(sh(repo, 'stash', 'show', '--name-only')).toBe('[id].ts')
})

it('unstages, copies and describes only the file it was asked to', async () => {
  sh(repo, 'add', '.')
  await gitUnstage(host, repo, ['[id].ts'])
  expect(sh(repo, 'diff', '--cached', '--name-only')).toBe('i.ts')
  expect(await gitLocalPatch(host, repo, ['[id].ts'], [])).not.toContain('i.ts')
  expect(await gitDescribeChanges(host, repo, [{ path: '[id].ts', status: 'modified' }])).not.toContain('i.ts')
})
