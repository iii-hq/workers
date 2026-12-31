/* What a stash's message is written from, asked of a real git. What a diff may
   hold is in describe-changes.git.test.ts. */

import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { writeStashMessage } from '../written-texts'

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
const { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync }: {
  mkdirSync(path: string, options: { recursive: true }): void
  mkdtempSync(prefix: string): string
  realpathSync(path: string): string
  rmSync(path: string, options?: { recursive: true; force: true }): void
  writeFileSync(path: string, text: string): void
} = await import('node:fs' as string)
const { tmpdir }: { tmpdir(): string } = await import('node:os' as string)
const { dirname, join }: { dirname(path: string): string; join(...parts: string[]): string } = await import(
  'node:path' as string
)
const { env }: { env: Record<string, string | undefined> } = await import('node:process' as string)

vi.mock('../writing-scope', () => ({ writingScope: async () => [] }))
vi.mock('@iii-dev/console-ui/format', () => ({ errorMessage: String }))

const CLEAN = { ...env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1' }

let repo: string
let bases: string[]
let globs: string[]
let sent: string

const host = {
  iii: {
    call: async (id: string, payload: { args: string[]; cwd: string; stdin?: string; text: string }) => {
      if (id === 'coder::info') return { base_paths: bases, non_accessible_globs: globs }
      if (id === 'shell::exec') {
        const { args, cwd, stdin: input } = payload
        const out = spawnSync('git', args, { cwd, input, encoding: 'utf8', env: CLEAN })
        return { exit_code: out.status, stdout: out.stdout, stderr: out.stderr, timed_out: false }
      }
      sent = payload.text
      return { text: 'written' }
    },
  },
} as unknown as Host

const git = (...args: string[]) =>
  execFileSync('git', ['-c', 'user.name=Ada', '-c', 'user.email=ada@example.com', ...args], { cwd: repo, env: CLEAN })
const put = (path: string, text: string) => {
  mkdirSync(dirname(join(repo, path)), { recursive: true })
  writeFileSync(join(repo, path), `${text}\n`)
}

beforeEach(() => {
  repo = realpathSync(mkdtempSync(join(tmpdir(), 'written-texts-')))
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

it('writes about everything a stash takes, also outside the open folder', async () => {
  commit()
  put('a.ts', 'outside')
  put('.env', 'HIDDEN')
  await writeStashMessage(host, join(repo, 'app'), { untracked: false })
  expect(sent).toContain('+outside')
  expect(sent).not.toContain('HIDDEN')
})
