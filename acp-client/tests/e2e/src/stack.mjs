// A real engine, the workers a conversation of an ACP agent needs, and the
// scripted agent, on a free port and in a folder of their own. Nothing of the
// person's is read: HOME is in that folder.
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { registerWorker } from 'iii-sdk'

const AGENT = fileURLToPath(new URL('./agent.mjs', import.meta.url))

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

/** The first true answer of `ask`, asked again until then. */
export async function until(what, ask, seconds = 60) {
  const end = Date.now() + seconds * 1000
  let last
  while (Date.now() < end) {
    try {
      last = await ask()
      if (last) return last
    } catch (error) {
      last = error?.message ?? error
    }
    await sleep(300)
  }
  throw new Error(`${what}: not within ${seconds} s (last: ${JSON.stringify(last)?.slice(0, 500)})`)
}

const freePort = () =>
  new Promise((resolve, reject) => {
    const server = createServer().on('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address()
      server.close(() => resolve(port))
    })
  })

/** `bin`: the folder with `iii` and the workers. */
export async function startStack(bin) {
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), 'acp-client-e2e-')))
  const at = (...parts) => path.join(root, ...parts)
  for (const dir of ['configuration', 'logs', 'home', 'project', 'sessions', 'skills', 'agents']) mkdirSync(at(dir))
  const write = (file, value) => {
    writeFileSync(at(file), JSON.stringify(value))
    return at(file)
  }

  const port = await freePort()
  const url = `ws://127.0.0.1:${port}`
  const env = { PATH: process.env.PATH, HOME: at('home'), LANG: 'en_US.UTF-8', RUST_LOG: 'info', III_TELEMETRY_ENABLED: 'false' }
  const children = {}
  // Also when the start fails: nothing may outlive the test, or hold it open.
  const killAll = () => Object.values(children).forEach((child) => child.kill('SIGKILL'))
  process.once('exit', killAll)
  const start = (name, args) => {
    const log = openSync(at('logs', `${name}.log`), 'a')
    children[name] = spawn(path.join(bin, name), args, { cwd: root, env, stdio: ['ignore', log, log] })
  }
  const worker = (name, config) => start(name, ['--url', url, ...(config ? ['--config', write(`${name}.yaml`, config)] : [])])

  const engine = {
    workers: [
      { name: 'iii-worker-manager', config: { host: '127.0.0.1', port } },
      { name: 'configuration', config: { adapter: { name: 'fs', config: { directory: at('configuration') } } } },
    ],
  }
  start('iii', ['--config', write('engine.yaml', engine), '--no-update-check'])
  const iii = registerWorker(url, { workerName: 'acp-client-e2e' })
  const call = (function_id, payload, timeoutMs = 20_000) => iii.call({ function_id, payload, timeoutMs })
  await until('the engine', () => call('engine::functions::list', {}))

  worker('queue', { adapter: { name: 'builtin', config: { store_method: 'file_based', file_path: at('queue'), save_interval_ms: 1000 } } })
  worker('state')
  worker('iii-directory', { auto_download: false, skills_folder: at('skills'), agents_folder: at('agents') })
  worker('session-manager', { adapter: { name: 'fs', config: { data_dir: at('sessions') } } })
  worker('context-manager', { lease_dir: at('leases') })
  worker('cron')
  const harness = () => worker('harness', { default_filesystem_root: 'off' })
  harness()
  await until('the harness', () => call('harness::harnesses::list', {}))
  worker('acp-client')
  await until('acp-client', () => call('acp-client::agents::list', {}))
  await call('configuration::set', {
    id: 'acp-client',
    value: {
      agents: { scripted: { name: 'Scripted', command: process.execPath, args: [AGENT], env: { ANSWERS: at('answers') } } },
      auto_detect: false,
      login_shell_path: false,
      iii_cli: false,
      // Every request passes with no card, unless a hook refuses it.
      auto_allow: true,
    },
  })

  return {
    iii,
    call,
    project: at('project'),
    logs: at('logs'),
    /** What the agent was answered, in order. */
    answers: () => (existsSync(at('answers')) ? readFileSync(at('answers'), 'utf8').trim().split('\n') : []),
    kill: (name) => children[name].kill('SIGKILL'),
    /** Starts the harness again after a `kill`. */
    harness,
    async stop({ keep }) {
      for (const child of Object.values(children)) child.kill('SIGTERM')
      await sleep(1000)
      killAll()
      await iii.shutdown?.()
      if (!keep) rmSync(root, { recursive: true, force: true })
    },
  }
}
