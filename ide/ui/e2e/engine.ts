/* A real engine of this test alone, on a free port, in a folder of its own. */
import { type ChildProcess, execFile, spawn } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'

export interface Engine {
  url: string
  folder: string
  /** Starts another program beside it; it ends with the engine. */
  start: (program: string, args: string[]) => ChildProcess
  /** One call by the command line. */
  call: (id: string, payload: Record<string, unknown>) => Promise<any>
  stop: () => Promise<void>
}

const run = promisify(execFile)
/** Compose stops its workers one after another, each in up to 10 seconds. */
const STOP_MS = 25_000

const freePort = () =>
  new Promise<number>((resolve) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const address = server.address()
      server.close(() => resolve(typeof address === 'object' && address !== null ? address.port : 0))
    })
  })

export async function startEngine(iii: string): Promise<Engine> {
  const folder = mkdtempSync(path.join(tmpdir(), 'ide-documents-'))
  const port = await freePort()
  const url = `ws://127.0.0.1:${port}`
  // Nothing here may reach an engine or a home folder that is not this test's.
  const inherited = Object.entries(process.env).filter(([name]) => !name.startsWith('III_'))
  const env = { ...Object.fromEntries(inherited), HOME: folder, III_URL: url, III_ENGINE_WS_URL: url }
  const started: ChildProcess[] = []
  const start = (program: string, args: string[]) => {
    const child = spawn(program, args, { cwd: folder, stdio: 'ignore', env })
    started.push(child)
    return child
  }
  const config = path.join(folder, 'config.yaml')
  writeFileSync(config, `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${port} }\n`)
  start(iii, ['--no-update-check', '-c', config])
  return {
    url,
    folder,
    start,
    call: async (id, payload) => {
      try {
        const { stdout } = await run(iii, ['call', '--no-follow', '--engine', url, id, '--json', JSON.stringify(payload)], { cwd: folder, env, maxBuffer: 1 << 26 })
        return JSON.parse(stdout)
      } catch (error) {
        throw new Error(String((error as { stderr?: string }).stderr || error))
      }
    },
    stop: async () => {
      for (const child of started.reverse()) {
        if (child.exitCode !== null || child.signalCode !== null) continue
        const gone = new Promise((resolve) => child.once('exit', resolve))
        child.kill()
        const late = setTimeout(() => child.kill('SIGKILL'), STOP_MS)
        await gone
        clearTimeout(late)
      }
      rmSync(folder, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    },
  }
}
