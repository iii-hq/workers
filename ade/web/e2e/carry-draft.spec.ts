import { spawn } from 'node:child_process'
import { randomInt } from 'node:crypto'
import { once } from 'node:events'
import { mkdir, writeFile } from 'node:fs/promises'
import net from 'node:net'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { registerWorker } from 'iii-browser-sdk'
import type { CallFn } from '../src/lib/attachments/shared'
import { carriedChatId, carryChat } from '../src/lib/carry-draft'
import type { SessionMeta } from '../src/lib/sessions/types'

async function freePort() {
  for (;;) {
    const port = randomInt(20000, 32768)
    const server = net.createServer().listen(port, '127.0.0.1')
    try {
      await once(server, 'listening')
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'EADDRINUSE') continue
      throw error
    }
    server.close()
    await once(server, 'close')
    return port
  }
}

type Cleanup = () => Promise<void>

// Each engine has its own session store. No harness or model is needed.
async function startEngine(
  name: string,
  engine: string,
  session: string,
  cleanup: Cleanup[],
): Promise<CallFn> {
  const dir = test.info().outputPath(name)
  await mkdir(dir, { recursive: true })
  const port = await freePort()
  const url = `ws://127.0.0.1:${port}`
  const start = async (binary: string, args: string[]) => {
    const child = spawn(path.resolve(binary), args, {
      cwd: dir,
      env: {
        HOME: dir,
        PATH: process.env.PATH,
        LLVM_PROFILE_FILE: process.env.LLVM_PROFILE_FILE,
        III_ENGINE_WS_URL: url,
        III_URL: url,
      },
      stdio: ['ignore', 'ignore', 'inherit'],
    })
    await once(child, 'spawn')
    cleanup.push(async () => {
      if (child.exitCode !== null || child.signalCode !== null) return
      const closed = once(child, 'close')
      child.kill('SIGTERM')
      const force = setTimeout(() => child.kill('SIGKILL'), 3000)
      await closed
      clearTimeout(force)
    })
  }
  await writeFile(
    path.join(dir, 'engine.yaml'),
    `workers:
  - name: iii-worker-manager
    config:
      host: 127.0.0.1
      port: ${port}
  - name: configuration
    config:
      adapter:
        name: fs
        config:
          directory: ./configuration
`,
  )
  await writeFile(
    path.join(dir, 'session.yaml'),
    'adapter:\n  name: fs\n  config:\n    data_dir: ./sessions\n',
  )
  await start(engine, ['--config', 'engine.yaml', '--no-update-check'])
  await expect(async () => {
    const socket = net.connect(port, '127.0.0.1')
    await once(socket, 'connect')
    socket.destroy()
  }).toPass({ timeout: 15000 })

  const sdk = registerWorker(url)
  cleanup.push(() => sdk.shutdown())
  const call: CallFn = (function_id, payload) =>
    sdk.call({ function_id, payload, timeoutMs: 5000 })
  await start(session, ['--url', url, '--config', 'session.yaml'])
  await expect(async () => {
    await call('session::list', {})
  }).toPass({ timeout: 15000 })
  return call
}

test('a draft and its file go only to the other engine until undo', async () => {
  const engine = process.env.III_BIN || process.env.III_ENGINE_BIN
  const session = process.env.SESSION_MANAGER_BIN
  if (!engine || !session) {
    const why =
      'Set III_BIN and SESSION_MANAGER_BIN to run with two real engines.'
    if (process.env.III_E2E_REQUIRE === '1' || process.env.CI)
      throw new Error(why)
    test.skip(true, why)
    return
  }

  const cleanup: Cleanup[] = []
  try {
    const here = await startEngine('here', engine, session, cleanup)
    const there = await startEngine('there', engine, session, cleanup)
    const text = '  first line\n    second line\n'
    const file = new File(['notes\n'], 'notes.txt', { type: 'text/plain' })
    const { name, type, size } = file
    const carry = carryChat(
      () => ({
        text,
        title: 'Notes',
        attachments: [{ id: 'chip', name, type, size, file }],
        harness: 'iii',
        metadata: {},
      }),
      () => {},
    )
    const session_id = carriedChatId(carry.hash)
    expect(session_id).toBeTruthy()
    await carry.write(there)
    expect(await here('session::list', {})).toMatchObject({ sessions: [] })
    const { meta } = (await there('session::get', { session_id })) as {
      meta: SessionMeta
    }
    expect(meta).toMatchObject({
      session_id,
      title: 'Notes',
      kind: 'user',
      message_count: 0,
      draft: text,
      draft_attachments: [{ name, mime: type, size }],
    })
    const attachment_id = meta.draft_attachments?.[0].attachment_id
    const readFile = () =>
      there('session::get-attachment', { session_id, attachment_id })
    expect(await readFile()).toMatchObject({ data: btoa(await file.text()) })

    await carry.undo(there)
    expect(await there('session::get', { session_id })).toBeNull()
    expect(await readFile()).toBeNull()
  } finally {
    await Promise.all(cleanup.reverse().map((stop) => stop()))
  }
})
