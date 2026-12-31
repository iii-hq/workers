// A real engine, the workers a Claude Code conversation needs, and the real
// Claude Code against the made-up API, each on a free port and in a folder of
// its own. Nothing of the person's is read: HOME is the folder.
import { spawn, spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, openSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { registerWorker } from 'iii-sdk'
import { startApi } from './api.mjs'

const CLAUDE = fileURLToPath(new URL('../node_modules/.bin/claude', import.meta.url))
const KEY = 'made-up-key-000000000'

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
  // Its real path: Claude Code asks for trust by it.
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), 'claude-code-e2e-')))
  const at = (...parts) => path.join(root, ...parts)
  for (const dir of ['configuration', 'logs', 'home/claude', 'project', 'state', 'sessions', 'skills', 'agents']) mkdirSync(at(dir), { recursive: true })
  const write = (file, value) => {
    writeFileSync(at(file), JSON.stringify(value))
    return at(file)
  }

  const api = await startApi()
  const port = await freePort()
  const claudeEnv = { ANTHROPIC_BASE_URL: `http://127.0.0.1:${api.port}`, ANTHROPIC_API_KEY: KEY }
  write('home/claude/.claude.json', {
    hasCompletedOnboarding: true,
    theme: 'dark',
    customApiKeyResponses: { approved: [KEY.slice(-20)], rejected: [] },
    projects: { [at('project')]: { hasTrustDialogAccepted: true } },
  })
  write('home/claude/settings.json', {
    env: { ...claudeEnv, CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '1' },
    permissions: { allow: ['Bash(touch:*)'] },
  })

  const url = `ws://127.0.0.1:${port}`
  const env = {
    PATH: process.env.PATH,
    HOME: at('home'),
    LANG: 'en_US.UTF-8',
    TERM: 'xterm-256color',
    RUST_LOG: 'info',
    III_TELEMETRY_ENABLED: 'false',
    DISABLE_AUTOUPDATER: '1',
    ...claudeEnv,
  }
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
  const iii = registerWorker(url, { workerName: 'claude-code-e2e' })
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
  // `stream: false` keeps it in its terminal, where the gate is a hook command.
  worker('provider-claude-code', { harness: { claude: CLAUDE, config_dir: at('home/claude'), state_dir: at('state/claude'), stream: false } })

  // Claude Code's sessions run in the background, and outlive the worker.
  const claude = (...args) => spawnSync(CLAUDE, args, { cwd: at('project'), env: { ...env, CLAUDE_CONFIG_DIR: at('home/claude') }, encoding: 'utf8', timeout: 20_000 })
  const sessions = () => {
    const said = claude('agents', '--json').stdout?.trim()
    return said ? JSON.parse(said).filter((row) => row.id) : []
  }

  return {
    api,
    iii,
    call,
    project: at('project'),
    logs: at('logs'),
    kill: (name) => children[name].kill('SIGKILL'),
    /** Starts the harness again after a `kill`. */
    harness,
    async stop({ keep }) {
      for (const { id } of sessions()) claude('stop', id)
      const left = sessions().map((row) => row.id)
      if (left.length) console.log(`Claude Code still runs: ${left.join(', ')}`)
      for (const child of Object.values(children)) child.kill('SIGTERM')
      await sleep(1000)
      killAll()
      await iii.shutdown?.()
      api.close()
      if (!keep) rmSync(root, { recursive: true, force: true })
    },
  }
}
