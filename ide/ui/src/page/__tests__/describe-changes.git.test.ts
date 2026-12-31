/* What reaches the model, asked of a real git: whether a file's content is in
   a diff is git's decision, not this page's. */

import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { describeChanges } from '../describe-changes'

// Typed by hand: the worker UI tsconfig carries no Node types.
interface Options {
  cwd: string
  env: Record<string, string | undefined>
}
interface Output {
  status: number | null
  stdout: string
  stderr: string
}
const { execFileSync, spawnSync }: {
  execFileSync(command: string, args: string[], options: Options): unknown
  spawnSync(command: string, args: string[], options: Options & { encoding: 'utf8'; input?: string }): Output
} = await import('node:child_process' as string)
const { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync }: {
  mkdirSync(path: string, options: { recursive: true }): void
  mkdtempSync(prefix: string): string
  realpathSync(path: string): string
  rmSync(path: string, options?: { recursive: true; force: true }): void
  symlinkSync(target: string, path: string): void
  writeFileSync(path: string, text: string): void
} = await import('node:fs' as string)
const { tmpdir }: { tmpdir(): string } = await import('node:os' as string)
const { dirname, join }: { dirname(path: string): string; join(...parts: string[]): string } = await import(
  'node:path' as string
)
const { env }: { env: Record<string, string | undefined> } = await import('node:process' as string)

vi.mock('@iii-dev/console-ui/format', () => ({ errorMessage: String }))

const CLEAN = { ...env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1' }

let repo: string
let bases: string[]
let globs: string[] | undefined

const host = {
  iii: {
    call: async (id: string, payload: { args: string[]; cwd: string; stdin?: string }) => {
      if (id === 'coder::info') return { base_paths: bases, non_accessible_globs: globs }
      if (id === 'shell::exec') {
        const { args, cwd, stdin: input } = payload
        const out = spawnSync('git', args, { cwd, input, encoding: 'utf8', env: CLEAN })
        return { exit_code: out.status, stdout: out.stdout, stderr: out.stderr, timed_out: false }
      }
      throw new Error(`no ${id}`)
    },
  },
} as unknown as Host

const git = (...args: string[]) =>
  execFileSync('git', ['-c', 'user.name=Ada', '-c', 'user.email=ada@example.com', ...args], { cwd: repo, env: CLEAN })
const put = (path: string, text: string) => {
  mkdirSync(dirname(join(repo, path)), { recursive: true })
  writeFileSync(join(repo, path), `${text}\n`)
}
const modified = (...paths: string[]) => paths.map((path) => ({ path, status: 'modified' as const }))

beforeEach(() => {
  repo = realpathSync(mkdtempSync(join(tmpdir(), 'describe-changes-')))
  bases = [repo]
  globs = ['**/.env', 'secret.txt']
  git('init', '-q', '-b', 'main')
  for (const path of ['a.ts', '.env', 'secret.txt', 'app/b.ts', 'app/secret.txt', 'app/.env']) put(path, 'before')
})
afterEach(() => rmSync(repo, { recursive: true, force: true }))

const commit = () => {
  git('add', '-A', '-f')
  git('commit', '-q', '-m', 'Begin')
}

it('has the content of a file, and only the name of a protected one', async () => {
  commit()
  put('a.ts', 'shown')
  put('.env', 'HIDDEN')
  const text = await describeChanges(host, repo, modified('a.ts', '.env'))
  expect(text).toContain('+shown')
  expect(text).toContain('- .env')
  expect(text).not.toContain('HIDDEN')
})

it('takes the name of a file for a name, not for a pattern', async () => {
  put('*.txt', 'before')
  commit()
  put('*.txt', 'shown')
  put('secret.txt', 'HIDDEN')
  const text = await describeChanges(host, repo, modified('*.txt', 'secret.txt'))
  expect(text).toContain('+shown')
  expect(text).not.toContain('HIDDEN')
})

it('leaves a protected file out where a file has become its folder', async () => {
  commit()
  rmSync(join(repo, 'a.ts'))
  put('a.ts/.env', 'HIDDEN')
  git('add', '-A', '-f')
  const text = await describeChanges(host, repo, [
    { path: 'a.ts', status: 'deleted' },
    { path: 'a.ts/.env', status: 'added' },
  ])
  expect(text).not.toContain('HIDDEN')
})

it('leaves a protected file out that was moved away from a folder which is a file now', async () => {
  put('conf/.env', 'HIDDEN')
  commit()
  git('mv', 'conf/.env', 'settings.txt')
  rmSync(join(repo, 'conf'), { recursive: true, force: true })
  put('conf', 'shown')
  git('add', '-A', '-f')
  const text = await describeChanges(host, repo, [
    { path: 'settings.txt', status: 'renamed', renameFrom: 'conf/.env' },
    { path: 'conf', status: 'added' },
  ])
  expect(text).toContain('+shown')
  expect(text).not.toContain('HIDDEN')
})

it('protects what any of the base paths protects, through a link too', async () => {
  commit()
  bases = [repo, join(repo, 'app')]
  put('app/b.ts', 'shown')
  put('app/secret.txt', 'HIDDEN')
  const link = `${repo}-link`
  symlinkSync(join(repo, 'app'), link)
  try {
    for (const root of [join(repo, 'app'), link]) {
      const text = await describeChanges(host, root, modified('b.ts', 'secret.txt'))
      expect(text).toContain('+shown')
      expect(text).not.toContain('HIDDEN')
    }
  } finally {
    rmSync(link)
  }
})

it('names a file that becomes a protected one, and shows neither side', async () => {
  put('settings.txt', 'HIDDEN')
  commit()
  git('mv', 'settings.txt', 'app/new.env')
  globs = ['**/*.env']
  const text = await describeChanges(host, repo, [{ path: 'app/new.env', status: 'renamed', renameFrom: 'settings.txt' }])
  expect(text).toBe('Changed too, but not shown here:\n- app/new.env')
})

it('names a file that was a protected one, and shows neither side', async () => {
  commit()
  git('mv', '.env', 'settings.txt')
  put('settings.txt', 'HIDDEN')
  const text = await describeChanges(host, repo, [{ path: 'settings.txt', status: 'renamed', renameFrom: '.env' }])
  expect(text).toBe('Changed too, but not shown here:\n- settings.txt')
})

it('has nothing to say where nothing has changed after all', async () => {
  commit()
  await expect(describeChanges(host, repo, modified('a.ts'))).rejects.toThrow('no changes')
})

it('writes from nothing when the worker names no list, and from everything when the list is empty', async () => {
  commit()
  put('.env', 'after')
  globs = undefined
  await expect(describeChanges(host, repo, modified('.env'))).rejects.toThrow("doesn't say which files are protected")
  globs = []
  expect(await describeChanges(host, repo, modified('.env'))).toContain('+after')
})
