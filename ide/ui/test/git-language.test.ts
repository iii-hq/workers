/* The page reads why git refused, on a machine whose git speaks German. */

import { spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { Host } from '@iii-dev/console-ui'
import { afterAll, afterEach, beforeAll, beforeEach, expect, it } from 'vitest'
import { CheckoutBlocked, checkoutBranch, mergeIntoCurrent } from '../src/page/branch-actions'
import { loadDiffContents } from '../src/page/diff-load'
import { gitChanges } from '../src/page/git'
import { gitPush } from '../src/page/git-actions'
import { gitLog } from '../src/page/git-log'
import { readRefs } from '../src/page/git-log-window'
import { fetchAll, listWorktrees } from '../src/page/worktrees'
import { commit, env, host, sh } from './git-host'

const GERMAN = { LC_ALL: 'en_US.UTF-8', LANGUAGE: 'de' }
// Not every git comes with its translations, nor every machine with a locale.
const refusal = spawnSync('git', ['-C', '/', 'status'], { env: { ...env, ...GERMAN }, encoding: 'utf8' }).stderr
const speaksGerman = refusal !== '' && !refusal.includes('not a git repository')

let dir: string
let repo: string

const before = { LC_ALL: env.LC_ALL, LANGUAGE: env.LANGUAGE }
beforeAll(() => void Object.assign(env, GERMAN))
afterAll(() => void Object.assign(env, before))

beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-german-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  repo = join(dir, 'repo')
  sh(dir, 'init', '-q', '-b', 'main', repo)
  commit(repo, 'a.txt', 'a\n', 'one')
})

afterEach(() => rmSync(dir, { recursive: true, force: true }))

it('every git the page starts is asked for English', async () => {
  const asked: { args: string[]; language?: string }[] = []
  const listening = {
    iii: {
      call: (fn: string, payload: { args: string[]; env?: Record<string, string> }) => {
        if (fn === 'shell::exec') asked.push({ args: payload.args, language: payload.env?.LANGUAGE })
        return host.iii.call(fn, payload)
      },
    },
  } as unknown as Host
  await gitChanges(listening, repo)
  await gitLog(listening, repo)
  await loadDiffContents(listening, repo, 'a.txt', { type: 'staged' }, { get: async () => null })
  await fetchAll(listening, await listWorktrees(listening, repo))
  expect(asked.length).toBeGreaterThan(5)
  expect(asked.filter(({ language }) => language !== 'C')).toEqual([])
})

it.runIf(speaksGerman)('a folder outside every repository is no fault', async () => {
  const plain = join(dir, 'plain')
  mkdirSync(plain)
  expect(await gitChanges(host, plain)).toEqual({ kind: 'not-a-repo' })
  expect(await readRefs(host, plain)).toBeNull()
})

it.runIf(speaksGerman)('the first push of a new branch sets its upstream', async () => {
  const origin = join(dir, 'origin.git')
  sh(dir, 'clone', '-q', '--bare', repo, origin)
  sh(repo, 'remote', 'add', 'origin', origin)
  sh(repo, 'switch', '-q', '-c', 'feature')
  await gitPush(host, repo)
  expect(sh(origin, 'rev-parse', 'feature')).toBe(sh(repo, 'rev-parse', 'feature'))
})

it.runIf(speaksGerman)('a conflict and a blocked checkout are recognised', async () => {
  sh(repo, 'switch', '-q', '-c', 'side')
  commit(repo, 'a.txt', 'side\n', 'on the side')
  sh(repo, 'switch', '-q', 'main')
  writeFileSync(join(repo, 'a.txt'), 'mine\n')
  const blocked = await checkoutBranch(host, repo, 'side').catch((error: unknown) => error)
  expect(blocked).toBeInstanceOf(CheckoutBlocked)
  expect((blocked as CheckoutBlocked).files).toEqual(['a.txt'])
  commit(repo, 'a.txt', 'main\n', 'on main')
  await expect(mergeIntoCurrent(host, repo, 'main', 'side')).rejects.toThrow(/the merge stopped on conflicts/)
})

it.runIf(speaksGerman)('a file with other letters that is new has an empty old side', async () => {
  writeFileSync(join(repo, 'größe.txt'), 'neu\n')
  sh(repo, 'add', 'größe.txt')
  const contents = await loadDiffContents(host, repo, 'größe.txt', { type: 'staged' }, { get: async () => null })
  expect(contents).toMatchObject({ oldContents: '', newContents: 'neu\n' })
})
