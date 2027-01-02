/* The same lookup against the real IDE worker on a real engine: what it answers
   for a folder, a missing or closed place, a symlink and a pattern is what the
   lookup stands on. Needs III_BIN and III_IDE_BIN; CI has them and says so with
   III_E2E_REQUIRE. */
import { type ChildProcess, execFile, spawn } from 'node:child_process'
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import type { CallFn } from './attachments/shared'
import { findChatFile } from './find-chat-file'

// Every step of a lookup is a program of its own here.
vi.setConfig({ testTimeout: 30_000 })

const { III_BIN = '', III_IDE_BIN = '', III_E2E_REQUIRE } = process.env

it.runIf(III_E2E_REQUIRE)('has the programs it needs', () => {
  expect([III_BIN, III_IDE_BIN].filter(Boolean)).toHaveLength(2)
})

const freePort = () =>
  new Promise<number>((resolve) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const address = server.address()
      const port = typeof address === 'object' ? (address?.port ?? 0) : 0
      server.close(() => resolve(port))
    })
  })

describe.runIf(III_BIN && III_IDE_BIN)('with the real IDE worker', () => {
  const started: ChildProcess[] = []
  let home = ''
  let at = (_: string) => ''
  let call: CallFn

  beforeAll(async () => {
    home = realpathSync(mkdtempSync(path.join(tmpdir(), 'chat-files-')))
    at = (file) => path.join(home, file)
    for (const file of [
      'repo/.git/HEAD',
      'repo/src/both.ts',
      'repo/.wt/1/.git',
      'repo/api/gate.ts',
      'repo/web/gate.ts',
      'repo/web/app/[id].tsx',
      'repo/web/only.ts',
      'repo/.env',
      'other/.git/HEAD',
      'other/src/both.ts',
      'other/src/press.ts',
      'other/deep/down/cider.md',
      'other/.env',
      'plain/lost.ts',
      'helper/.git',
      'helper/src/both.ts',
      'helper/docs/found.md',
      'shut/here.ts',
    ]) {
      mkdirSync(path.dirname(at(file)), { recursive: true })
      writeFileSync(at(file), file)
    }
    symlinkSync(at('repo'), at('link'))
    chmodSync(at('shut'), 0)

    const port = await freePort()
    const url = `ws://127.0.0.1:${port}`
    // Nothing here may reach an engine or a home folder that is not this test's.
    const inherited = Object.entries(process.env).filter(
      ([name]) => !name.startsWith('III_'),
    )
    const env = {
      ...Object.fromEntries(inherited),
      HOME: home,
      III_URL: url,
      III_TELEMETRY_ENABLED: 'false',
      III_ENGINE_WS_URL: url,
    }
    const start = (program: string, args: string[]) =>
      started.push(spawn(program, args, { cwd: home, env, stdio: 'ignore' }))
    writeFileSync(
      at('config.yaml'),
      `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${port} }\n`,
    )
    start(III_BIN, ['--no-update-check', '-c', at('config.yaml')])
    start(III_IDE_BIN, ['--url', url])
    const run = promisify(execFile)
    call = (async (id: string, payload: Record<string, unknown>) => {
      const json = JSON.stringify(payload)
      const args = ['call', '--no-follow', '--engine', url, id, '--json', json]
      try {
        return JSON.parse((await run(III_BIN, args, { cwd: home, env })).stdout)
      } catch (error) {
        throw new Error(String((error as { stderr?: string }).stderr || error))
      }
    }) as CallFn
    // Two programs that start: there is no engine yet to hear events from.
    const ready = { paths: [{ path: at('repo/web/only.ts'), stat: true }] }
    await vi.waitFor(() => call('coder::read-file', ready), {
      timeout: 60_000,
      interval: 500,
    })
  }, 70_000)

  afterAll(async () => {
    for (const child of started.reverse()) {
      if (child.exitCode !== null || child.signalCode !== null) continue
      const gone = new Promise((resolve) => child.once('exit', resolve))
      child.kill()
      const late = setTimeout(() => child.kill('SIGKILL'), 10_000)
      await gone
      clearTimeout(late)
    }
    if (home === '') return
    chmodSync(at('shut'), 0o700)
    rmSync(home, { recursive: true, force: true, maxRetries: 5 })
  }, 40_000)

  /** What a link opens in a chat in `repo`, after work in these folders. */
  const find = (
    link: string,
    worked: string[] = [],
    chat = 'repo',
    subAgents: string[] = [],
  ) =>
    findChatFile(
      link,
      at(chat),
      call,
      async () => ({ folders: worked.map(at), former: [], complete: true }),
      async () => ({ folders: subAgents.map(at), complete: true }),
    )

  it('takes the path as written, and the one file that ends in it', async () => {
    expect(await find('src/both.ts', ['other'])).toBe(at('repo/src/both.ts'))
    expect(await find('only.ts')).toBe(at('repo/web/only.ts'))
    expect(await find('[id].tsx')).toBe(at('repo/web/app/[id].tsx'))
    expect(await find('gone.ts', ['other'])).toBe(at('repo/gone.ts'))
  })

  it('finds a file in another checkout, from any folder of it', async () => {
    expect(await find('src/press.ts', ['other'])).toBe(at('other/src/press.ts'))
    for (const folder of ['other', 'other/src'])
      expect(await find('cider.md', [folder])).toBe(
        at('other/deep/down/cider.md'),
      )
    // `plain` is no checkout: only what is right there counts.
    expect(await find('lost.ts', ['plain'])).toBe(at('plain/lost.ts'))
    expect(await find('lost.ts', ['.'])).toBe(at('repo/lost.ts'))
  })

  it('leaves the choice of several', async () => {
    await expect(find('gate.ts')).rejects.toMatchObject({
      files: [at('repo/api/gate.ts'), at('repo/web/gate.ts')],
      more: false,
    })
  })

  it('counts the rest of the chat’s own checkout before another one’s opens', async () => {
    expect(await find('both.ts', ['repo'], 'repo/web')).toBe(
      at('repo/src/both.ts'),
    )
    expect(await find('gate.ts', ['repo'], 'repo/web')).toBe(
      at('repo/web/gate.ts'),
    )
    // Where it worked comes first.
    await expect(
      find('both.ts', ['other/deep'], 'repo/web'),
    ).rejects.toMatchObject({
      files: [at('other/src/both.ts'), at('repo/src/both.ts')],
    })
    // Nobody was anywhere else: nothing beyond the chat's folder is searched.
    expect(await find('both.ts', [], 'repo/web')).toBe(at('repo/web/both.ts'))
  })

  it('finds what only a sub-agent has, and prefers any other', async () => {
    const helped = (link: string, chat = 'repo') =>
      find(link, [], chat, ['gone', 'helper'])
    const found = at('helper/docs/found.md')
    for (const link of ['docs/found.md', './docs/found.md', 'found.md'])
      expect(await helped(link)).toBe(found)
    expect(await helped('both.ts')).toBe(at('repo/src/both.ts'))
    expect(await helped('both.ts', 'repo/web')).toBe(at('repo/src/both.ts'))
    expect(await helped('./found.md')).toBe(`${at('repo')}/./found.md`)
  })

  it('knows a worktree inside the folder where the agent was', async () => {
    const chat = 'repo/.wt/1'
    expect(await find('only.ts', ['repo'], chat)).toBe(at('repo/web/only.ts'))
    await expect(find('both.ts', ['repo', 'other'], chat)).rejects.toThrow(
      'Several files fit',
    )
  })

  it('passes over a folder that is gone, and is careful with a closed one', async () => {
    expect(await find('src/press.ts', ['gone', 'other'])).toBe(
      at('other/src/press.ts'),
    )
    // Root may look into any folder.
    if (process.getuid?.() === 0) return
    await expect(find('src/press.ts', ['shut', 'other'])).rejects.toMatchObject(
      {
        files: [at('other/src/press.ts')],
        more: 'elsewhere',
      },
    )
    expect(await find('only.ts', ['shut'])).toBe(at('repo/web/only.ts'))
  })

  it('leads to no protected file, here or elsewhere', async () => {
    expect(await find('.env', ['other'])).toBe(at('repo/.env'))
    expect(await find('.env', ['other'], 'repo/web')).toBe(at('repo/web/.env'))
  })

  it('knows the chat’s own checkout by its other path', async () => {
    expect(await find('only.ts', ['link/web'])).toBe(at('repo/web/only.ts'))
    expect(await find('only.ts', ['repo/api'], 'link/web')).toBe(
      at('link/web/only.ts'),
    )
  })
})
