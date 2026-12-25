import { strict as assert } from 'node:assert'
import { randomBytes, randomUUID } from 'node:crypto'
import { existsSync } from 'node:fs'
import { readFile, mkdir, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { spawn } from 'node:child_process'
import { createServer } from 'node:net'
import { setTimeout as delay } from 'node:timers/promises'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../../..')
// Playwright and Vite come from the Console SPA's install in the workspace pnpm store.
const require = createRequire(resolve(root, 'ade/web/package.json'))
const { chromium, expect } = require('@playwright/test')
// The bundled Playwright browser is not used: MESH_TEST_CHROMIUM_BIN (or the older PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH)
// names one; otherwise /usr/bin/chromium, then macOS system Chrome. No CI workflow runs this test yet.
const executablePath = [process.env.MESH_TEST_CHROMIUM_BIN, process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH, '/usr/bin/chromium', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome']
  .find((path) => path && existsSync(path))
assert(executablePath, 'set MESH_TEST_CHROMIUM_BIN to a Chromium or Chrome executable')
const artifacts = process.env.MESH_UI_ARTIFACTS ?? '/tmp/mesh-task22-render'
const opaqueOnly = process.env.MESH_UI_SCENARIO === 'opaque'
const focusOnly = process.env.MESH_UI_SCENARIO === 'focus'
const opaqueCase = process.env.MESH_UI_OPAQUE_CASE
await mkdir(artifacts, { recursive: true })
const portProbe = createServer()
await new Promise((resolve) => portProbe.listen(0, '127.0.0.1', resolve))
const port = Number(process.env.MESH_UI_TEST_PORT ?? portProbe.address().port)
await new Promise((resolve) => portProbe.close(resolve))
const url = `http://127.0.0.1:${port}`
// The isolated Console SPA uses its real loader/components; only the bus data is controlled.
const vite = spawn(process.execPath, [resolve(root, 'ade/web/node_modules/vite/bin/vite.js'), '--host', '127.0.0.1', '--port', String(port), '--strictPort'], {
  cwd: resolve(root, 'ade/web'), stdio: ['ignore', 'pipe', 'pipe'],
  env: { ...process.env, III_ENGINE_URL: 'ws://127.0.0.1:49853', III_CONSOLE_URL: 'http://127.0.0.1:49854' },
})
let viteLog = ''
vite.stdout.on('data', (b) => { viteLog += b })
vite.stderr.on('data', (b) => { viteLog += b })
let browser
try {
  let ready = false
  for (let attempt = 0; attempt < 120; attempt++) {
    try { if ((await fetch(url)).ok) { ready = true; break } } catch {}
    if (vite.exitCode !== null) throw new Error(`Vite exited ${vite.exitCode}: ${viteLog}`)
    await delay(250)
  }
  assert(ready, 'isolated Vite server started')
  browser = await chromium.launch({ executablePath, headless: true })
  const newCode = () => {
    const codeRaw = [...randomBytes(8)].map((n) => '0123456789ABCDEFGHJKMNPQRSTVWXYZ'[n % 32]).join('')
    return `${codeRaw.slice(0, 4)}-${codeRaw.slice(4)}`
  }
  // mesh::join::cycle replaces it, as the hub does.
  let joinCode = newCode()
  const tunnelURL = 'https://r0ute234abcd5678.abc234.opentunnel.xyz'
  // tunnel's entry as its manifest installs it: cloudflared, with github's webhooks target.
  const tunnelWorkerInstalled = {
    provider: 'cloudflared', targets: { webhooks: 'http://127.0.0.1:3112' }, cloudflared: 'cloudflared', state_path: 'data/tunnel/leases.json',
    startup_timeout_ms: 30000, max_retries: 3, retry_initial_ms: 1000, retry_max_ms: 30000, max_leases: 1024, max_lease_seconds: 2592000,
  }
  const schema = { type: 'object', properties: {
    public_url: { type: 'string' }, listen: { type: 'string' }, gateway_port: { type: 'integer', minimum: 1, maximum: 65535 },
    proxy_url: { type: 'string' }, stun_port: { type: 'integer', minimum: 0, maximum: 65535 },
    trusted_proxies: { type: 'array', items: { type: 'string' } },
    links: { description: 'Retired on 2026-11-10; ignored.' }, nodes: { description: 'Retired on 2026-11-10; ignored.' }, drives: { description: 'Retired on 2026-11-10; ignored.' },
  } }
  const entry = { id: 'mesh-lab', name: 'Mesh', description: 'Mesh hub and client networking', schema, metadata: { ui_form: 'mesh' } }
  // What replacing a raw root writes: defaultConfiguration() in page.tsx.
  const defaults = { public_url: '', listen: '0.0.0.0:49180', gateway_port: 49135, proxy_url: 'ws://127.0.0.1:49200', stun_port: 0, trusted_proxies: [] }
  // An entry written before 2026-11-10: the page and the form must carry links, nodes and drives through untouched.
  const initialConfig = { public_url: '', listen: '${MESH_LISTEN:0.0.0.0:49180}', gateway_port: 49135, proxy_url: 'ws://127.0.0.1:49200', stun_port: 0, trusted_proxies: [], links: [], nodes: {}, drives: {} }
  // Offline first, and archive-laptop sorts before every online name: the page must list online machines first, then by name.
  const lastSeen = new Date(Date.now() - 3_600_000).toISOString()
  // Each shared worker carries its function ids, sorted; the hub holds them in the namespace named after the machine. An id
  // need not start with its worker's name: ide registers coder::* and shell::*. Two machines share shell::exec.
  const nodes = [
    { name: 'archive-laptop', address: 'fd7a:115c:a1e0::3', os: 'darwin', arch: 'arm64', version: '0.0.9', online: false, last_seen: lastSeen, path: 'relay', workers: [] },
    // The hub keeps an offline machine's last reported workers; their functions left with its bridge.
    { name: 'travel-laptop', address: 'fd7a:115c:a1e0::4', os: 'darwin', arch: 'arm64', version: '0.1.0', online: false, last_seen: lastSeen, path: 'relay',
      workers: [{ name: 'mesh-probe', state: 'shared', functions: ['mesh-probe::echo'] }] },
    { name: 'linux-workstation', address: 'fd7a:115c:a1e0::2', os: 'linux', arch: 'amd64', version: '0.1.0', online: true, path: 'direct',
      workers: [{ name: 'ide', state: 'shared', functions: ['coder::read-file', 'shell::exec'] }] },
    { name: 'gpu-box', address: 'fd7a:115c:a1e0::5', os: 'linux', arch: 'amd64', version: '0.1.0', online: true, path: 'direct',
      workers: [{ name: 'browser', state: 'shared', functions: ['browser::act', 'browser::chromium::install'] },
        { name: 'image-resize', state: 'shared', functions: ['image_resize::resize', 'image_resize::thumbnail'] }, { name: 'shell', state: 'shared', functions: ['shell::exec'] },
        { name: 'tmux', state: 'pending', functions: [] }] },
  ]
  // The hub engine's function list supplies the descriptions, each machine's rows in its namespace: linux-workstation's
  // shell::exec has none and gpu-box's has its own, image_resize::thumbnail has no row yet.
  const bridge = (machine) => `rbac-proxy:${machine}::mesh-bridge`
  const longFunction = { function_id: `archive_${'x'.repeat(60)}::fetch`, namespace: 'engineering-workstation-archive', worker_name: bridge('engineering-workstation-archive'),
    description: `Fetches https://api.example.com/v1/${'abcdef0123456789'.repeat(5)}` }
  const hubFunctions = [
    { function_id: 'shell::exec', namespace: 'linux-workstation', worker_name: bridge('linux-workstation') },
    { function_id: 'coder::read-file', namespace: 'linux-workstation', worker_name: bridge('linux-workstation'), description: 'Reads a file from the workspace' },
    { function_id: 'mesh-node::status', namespace: 'linux-workstation', worker_name: 'rbac-proxy:linux-workstation::mesh-node' },
    { function_id: 'image_resize::resize', namespace: 'gpu-box', worker_name: bridge('gpu-box'), description: 'Resizes an image' },
    { function_id: 'browser::act', namespace: 'gpu-box', worker_name: bridge('gpu-box'), description: `Interact with the page: click, hover, type, select, press, scroll or drag. ${'A ref is scrolled into view first. '.repeat(6)}` },
    { function_id: 'shell::exec', namespace: 'gpu-box', worker_name: bridge('gpu-box'), description: 'Runs a command on the GPU box' },
    longFunction,
  ]
  const longNodes = [{ ...nodes[2], name: 'engineering-workstation-archive', path: 'relay / ' + 'long-network-path/'.repeat(12), version: '0.1.0-build-' + '1234567890'.repeat(8),
    workers: [{ name: 'worker-with-a-very-long-name', state: 'waiting for the saved operator to sign in', functions: [longFunction.function_id] },
      { name: 'another-worker-with-a-long-name', state: 'shared', functions: [] }] }]
  // The local engine's own functions, as engine::functions::list reports them with include_internal. An id need not start
  // with its worker's name (ide registers coder::, state registers harness::state::), and internal ones carry metadata.
  const longLocal = { function_id: `state::snapshots::${'x'.repeat(92)}::export`, worker_name: 'state',
    description: `Exports a snapshot to https://storage.example.com/v1/${'abcdef0123456789'.repeat(5)}` }
  const localFunctions = [
    { function_id: 'shell::exec', worker_name: 'shell', description: 'Runs a command' },
    { function_id: 'shell::spawn', worker_name: 'shell' },
    { function_id: 'state::get', worker_name: 'state', description: 'Reads a value' },
    { function_id: 'state::set', worker_name: 'state', description: 'Writes a value' },
    longLocal,
    { function_id: 'state::on-config-change', worker_name: 'state', metadata: { internal: true } },
    { function_id: 'harness::state::get', worker_name: 'state', description: 'Reads a session value', metadata: { internal: true } },
    { function_id: 'harness::run', worker_name: 'harness', description: 'Starts a turn' },
    { function_id: 'harness::sessions::list', worker_name: 'harness' },
    { function_id: 'harness::stop', worker_name: 'harness' },
    { function_id: 'harness::send', worker_name: 'harness', metadata: { internal: true } },
    { function_id: 'harness::turn', worker_name: 'harness', metadata: { internal: true, trace_hidden: true } },
    { function_id: 'coder::read-file', worker_name: 'ide', description: 'Reads a file from the workspace' },
    // A worker with internal functions only: the picker is the one way to share them.
    { function_id: 'telemetry::flush', worker_name: 'iii-telemetry', metadata: { internal: true } },
  ].map((fn) => ({ ...fn, namespace: 'project' }))
  // Never offered: the mesh's own, secrets and approval-gate, and the engine's own (listed only with include_internal).
  const neverListed = [
    { function_id: 'mesh::status', worker_name: 'mesh' }, { function_id: 'secrets::resolve', worker_name: 'secrets', metadata: { internal: true } },
    { function_id: 'approval-gate::ask', worker_name: 'approval-gate' }, { function_id: 'engine::functions::list', worker_name: 'iii-engine-functions' },
  ]
  // Status rows keyed by entry, as the worker builds them: an id entry takes its function from its worker's row, a worker
  // entry never covers an internal function, and an entry with no function is not running.
  const shareRows = (share, state) => share.map((entry) => {
    const ids = localFunctions.filter((fn) => entry.includes('::') ? fn.function_id === entry
      : fn.worker_name === entry && !fn.metadata?.internal && !share.includes(fn.function_id)).map((fn) => fn.function_id)
    return { worker: entry, state: ids.length ? state : 'not running', functions: ids }
  })
  // A client mirrors what the mesh shares with it under the mesh-mirror worker, each owner's in a namespace named after it.
  const mirrorFunctions = [
    { function_id: 'shell::exec', namespace: 'hub', worker_name: 'mesh-mirror', description: 'Runs the hub\'s command' },
    { function_id: 'image_resize::resize', namespace: 'gpu-box', worker_name: 'mesh-mirror', description: 'Resizes an image' },
  ]
  // What a connected client can call, by owner, hub first, as its mesh::status reports it: busy is a namespace in use here.
  const meshRemote = [{ machine: 'hub', functions: ['shell::exec', 'shell::spawn'] },
    { machine: 'busy', functions: [], path: 'hub', skipped: 'namespace busy is already in use on this engine' },
    { machine: 'gpu-box', functions: ['image_resize::resize', 'image_resize::thumbnail'] }]
  const results = []
  for (const viewport of [{ width: 1440, height: 1000 }, { width: 390, height: 844 }]) {
    for (const theme of ['light', 'dark']) {
      // That nothing is polled is checked in real time once: the page moves only on what the worker pushes.
      const timed = viewport.width === 1440 && theme === 'light'
      const context = await browser.newContext({ viewport, permissions: ['clipboard-read', 'clipboard-write'], reducedMotion: 'reduce' })
      const page = await context.newPage()
      const errors = []
      page.on('pageerror', (err) => errors.push(String(err)))
      page.on('console', (msg) => { if (msg.type() === 'error' && msg.text().includes('[iii-ui]')) errors.push(msg.text()) })
      await page.addInitScript((theme) => { localStorage.setItem('iii-theme', theme) }, theme)
      await page.route('**/runtime', (route) => route.fulfill({ json: { namespace: 'project' } }))
      for (const asset of ['page.js', 'styles.css']) {
        const body = await readFile(resolve(root, 'mesh/assets', asset))
        await page.route(`**/ui/mesh/${asset}*`, (route) => route.fulfill({ body, contentType: asset.endsWith('.js') ? 'text/javascript' : 'text/css' }))
      }
      let mode = 'loading'
      const waiting = []
      const saved = []
      const calls = []
      let config = structuredClone(initialConfig)
      let activeSchema = schema
      // What the running worker reports, as mesh::status (hub tunnelStatus, client status) would.
      let running = 'hub'
      let tunnelPhase = { state: 'starting' }
      // tunnel's raw entry; null while tunnel was never started (configuration::get answers NOT_FOUND).
      let tunnelWorkerConfig = null
      const tunnelWorkerSaved = []
      const TUNNEL_WORKER_ID = 'lab-tunnel'
      let clientState = 'connected'
      // The machines this context's hub lists; mesh::nodes::remove drops one.
      let hubNodes = nodes
      // What mesh::leave answers when the hub could not be told.
      let leaveWarning = 'The hub was not told (context deadline exceeded). It keeps listing this machine until it is removed there.'
      // The entry the hub last applied; null follows every save at once. Unset ${VAR} templates expand to their default.
      let applied = null
      // shared and catalog_skipped as the hub reports them, over what follows the applied entry.
      let hubExtra = {}
      const hubStatus = () => {
        const hub = applied ?? config
        const publicURL = String(hub?.public_url ?? '').replace(/\$\{\w+:?([^}]*)\}/g, '$1')
        const tunnel = hub?.tunnel?.enabled !== true ? undefined
          : publicURL ? { enabled: true, tunnel_id: 'mesh', state: 'overridden' }
          : { enabled: true, tunnel_id: 'mesh', ...tunnelPhase }
        const shared = shareRows(Array.isArray(hub?.share) ? hub.share : [], 'shared')
        return { version: '0.1.0', public_url: publicURL || tunnel?.url || '', ...(tunnel ? { tunnel } : {}), shared, catalog_skipped: [], ...hubExtra }
      }
      // Calls named in `hold` wait in `held` until release() answers them.
      let hold = new Set()
      const held = []
      // The page's latest mesh::on-node-changed and mesh::on-status-changed observes, to deliver events as the worker would.
      let nodeObserver = null
      let statusObserver = null
      let functionsObserver = null
      const release = () => held.splice(0).forEach((answer) => answer())
      // What the client worker has applied; null follows the saved entry at once. A worker lags a save until it handles the event.
      let appliedShare = null
      let hubName = null
      let requestedName = null
      let joinedHub = null
      // error, retrying and rename_error, as the worker reports them.
      let clientExtra = {}
      // What a joined client can call; a client that is not joined holds nothing.
      let clientRemote = meshRemote
      // Local functions a step registers for a while, beside localFunctions.
      let extraLocal = []
      // Only a joined node has a name; a removed one says how to come back, and a left one keeps the leave's warning.
      const clientStatus = () => {
        const joined = ['connected', 'renaming', 'restart required'].includes(clientState)
        const node = joined ? hubName ?? config.client?.name ?? '' : ''
        return { mode: 'client', hub_url: joinedHub ?? config.client?.hub_url ?? '', namespace: 'project', node, state: clientState,
          ...(joined ? { requested_name: requestedName ?? config.client?.name ?? '' } : {}),
          error: clientState === 'removed by hub' ? 'the hub removed this machine; leave the hub, then join with a new join code' : clientState === 'left hub' ? leaveWarning : '',
          shared: shareRows(appliedShare ?? config.client?.share ?? [], joined ? 'shared' : 'pending'),
          remote: joined ? clientRemote : [], ...clientExtra }
      }
      // One call of mesh::on-status-changed, delivered to the page's observer: the worker's current mesh::status.
      const pushStatus = () => {
        assert(statusObserver, 'the page observes mesh::on-status-changed')
        statusObserver.socket.send(JSON.stringify({ type: 'invokefunction', invocation_id: randomUUID(), function_id: statusObserver.frame.target.function_id,
          activation: { observer_id: statusObserver.frame.id }, data: running === 'client' ? clientStatus() : hubStatus() }))
      }
      await page.routeWebSocket('**/ws', (socket) => {
        socket.onMessage(async (message) => {
          const frame = JSON.parse(String(message))
          if (frame.type === 'invokefunction' && frame.function_id === 'engine::workers::register') {
            socket.send(JSON.stringify({ type: 'workerregistered', worker_id: randomUUID(), features: ['observe.v1', 'observe.v2', 'local-dispatch.v1'] }))
          }
          if (frame.type === 'registerfunction') socket.send(JSON.stringify({ type: 'functionregistered', id: frame.id, namespace: frame.namespace ?? 'project', revision: 0, local_dispatch: false, observers: [] }))
          if (frame.type === 'observe') socket.send(JSON.stringify({ type: 'observeresult', id: frame.id, state: 'active' }))
          if (frame.type === 'observe' && frame.source.function_id === 'mesh::on-node-changed') nodeObserver = { socket, frame }
          if (frame.type === 'observe' && frame.source.function_id === 'mesh::on-status-changed') statusObserver = { socket, frame }
          if (frame.type === 'observe' && frame.source.function_id === 'engine::on-functions-changed') functionsObserver = { socket, frame }
          if (frame.type === 'observe' && frame.source.function_id === 'ade::ui::on-assets-changed') {
            socket.send(JSON.stringify({ type: 'invokefunction', invocation_id: randomUUID(), function_id: frame.target.function_id,
              activation: { observer_id: frame.id }, data: { op: 'sync', assets: [{ path: 'mesh/styles.css', kind: 'style', hash: 'fixture-css' }, { path: 'mesh/page.js', kind: 'script', hash: 'fixture-js' }] } }))
          }
          if (frame.type !== 'invokefunction') return
          calls.push({ id: frame.function_id, namespace: frame.namespace, data: frame.data })
          const send = (result, error, code = 'UNAVAILABLE') => socket.send(JSON.stringify({ type: 'invocationresult', invocation_id: frame.invocation_id, function_id: frame.function_id, ...(error ? { error: { code, message: error } } : { result }) }))
          const answer = () => {
            switch (frame.function_id) {
              case 'mesh::configuration-id': assert.equal(frame.namespace, 'project'); return send({ id: 'mesh-lab' })
              case 'mesh::nodes::list': return mode === 'error' ? send(null, 'Mesh hub is unavailable. Reconnect, then retry.') : send(mode === 'empty' || mode === 'loading' ? [] : mode === 'long' ? longNodes : hubNodes)
              case 'mesh::nodes::remove':
                if (mode === 'remove-error') return send(null, 'The hub could not save its state.')
                assert(hubNodes.some((node) => node.name === frame.data.name), 'mesh::nodes::remove names a listed machine')
                hubNodes = hubNodes.filter((node) => node.name !== frame.data.name)
                return send({ removed: true, code: (joinCode = newCode()) })
              case 'mesh::leave':
                if (mode === 'leave-error') return send(null, 'not joined to a hub')
                clientState = 'left hub'
                return send({ hub_notified: !leaveWarning, warning: leaveWarning })
              // Like the hub, no join code while there is no public URL (configured or from a ready tunnel).
              case 'mesh::join::code': return mode === 'error' || !hubStatus().public_url ? send(null, 'public_url is not set') : send({ code: joinCode })
              case 'mesh::join::cycle': return mode === 'cycle-error' ? send(null, 'The hub could not store a new code.') : !hubStatus().public_url ? send(null, 'public_url is not set') : send({ code: (joinCode = newCode()) })
              case 'mesh::status': return send(running === 'client' ? clientStatus() : hubStatus())
              case 'compose::restart':
                if (frame.data.container === 'tunnel') return mode === 'tunnel-restart-error' ? send(null, 'compose could not restart tunnel') : send({ restarted: true })
                assert.deepEqual(frame.data, { container: 'mesh' }); running = config?.mode === 'client' ? 'client' : 'hub'; return send({})
              // Compose accepts the install and runs it later; the page learns of tunnel from its next read.
              case 'compose::add': return send({ operation_id: frame.data.operation_id, requested: 1, status: 'accepted' })
              // Compose names tunnel's entry after its namespace: the page must find it by its form, never by the bare name.
              case 'configuration::list': return send({ configurations: [{ ...entry, schema: activeSchema },
                ...(tunnelWorkerConfig === null ? [] : [{ id: TUNNEL_WORKER_ID, name: 'Tunnel', metadata: { ui_form: 'tunnel' } }])] })
              case 'configuration::schema':
                // The ADE asks for its own date format and clock too; this engine has none.
                if (['console-date-format', 'console-clock-format'].includes(frame.data.id)) return send(null, `configuration ${frame.data.id} not found`, 'NOT_FOUND')
                assert.equal(frame.data.id, 'mesh-lab'); return send({ ...entry, schema: activeSchema })
              case 'configuration::get':
                if (frame.data.id === TUNNEL_WORKER_ID) return mode === 'tunnel-read-error' ? send(null, 'the configuration worker is not responding')
                  : tunnelWorkerConfig === null ? send(null, `configuration ${TUNNEL_WORKER_ID} not found`, 'NOT_FOUND') : send({ id: TUNNEL_WORKER_ID, value: tunnelWorkerConfig })
                assert.equal(frame.data.id, 'mesh-lab'); return send({ id: 'mesh-lab', value: config })
              case 'configuration::set':
                if (frame.data.id === TUNNEL_WORKER_ID) { tunnelWorkerSaved.push(frame.data); tunnelWorkerConfig = frame.data.value; return send({ new_value: tunnelWorkerConfig }) }
                assert.equal(frame.data.id, 'mesh-lab'); saved.push(frame.data); config = frame.data.value; return send({ new_value: config, old_value: initialConfig })
              case 'engine::functions::list': {
                if (mode === 'functions-error') return send(null, 'Engine function list is unavailable.')
                const rows = [...(mode === 'no-workers' ? [] : [...localFunctions, ...extraLocal]), ...neverListed, ...hubFunctions, ...mirrorFunctions]
                // Like the engine: internal functions and the engine's own only when asked for.
                return send({ functions: frame.data?.include_internal ? rows : rows.filter((fn) => !fn.metadata?.internal && !fn.function_id.startsWith('engine::')) })
              }
              case 'ade::ui-manifest': return send({ warnings: [], disabled: false })
              case 'harness::sessions::list': return send({ sessions: [] })
              default: return send({})
            }
          }
          // The page's first reads stay pending until the loading state has been checked.
          if (frame.function_id.startsWith('mesh::') && frame.function_id !== 'mesh::configuration-id' && mode === 'loading') return void waiting.push(answer)
          if (hold.has(frame.function_id)) return void held.push(answer)
          answer()
        })
      })
      const capture = async (name) => {
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth), false, 'no page overflow')
        assert.deepEqual(errors, [], 'no uncaught render/injection errors')
        const measurements = await page.locator('.mesh-ui-main').evaluate((el) => ({ width: el.clientWidth, scrollWidth: el.scrollWidth }))
        assert(measurements.scrollWidth <= measurements.width, 'no content overflow inside the pane')
        const path = resolve(artifacts, `${viewport.width}-${theme}-${name}.png`)
        await page.screenshot({ path })
        results.push(path)
      }
      const statusCalls = () => calls.filter((call) => call.id === 'mesh::status').length
      const button = (name) => page.getByRole('button', { name, exact: true })
      const textbox = (name) => page.getByRole('textbox', { name, exact: true })
      // How machines reach the hub: 'Public tunnel' or 'Manual URL'.
      const reach = (name) => page.getByRole('button', { name, exact: true })
      const steps = page.getByRole('list', { name: 'Public tunnel setup', exact: true })
      const stepRow = (title) => steps.getByRole('listitem').filter({ has: page.getByText(title, { exact: true }) })
      const workerStep = stepRow('tunnel worker')
      const setupStep = stepRow('tunnel set up for mesh')
      const tunnelLine = stepRow('Tunnel')
      const saveBar = page.locator('.mesh-ui-save-bar')
      const badge = page.getByText('needed before machines can join', { exact: true })
      const dialog = page.getByRole('alertdialog')
      const inDialog = (name) => dialog.getByRole('button', { name, exact: true })
      const shareRow = (name) => page.locator('.mesh-ui-share > li').filter({ has: page.getByRole('switch', { name: `Share ${name}`, exact: true }) })
      // A share row's disclosure, its inventory line, a state badge and its picker controls.
      const rowDetails = (name) => shareRow(name).locator(':scope > details')
      const rowSummary = (name) => shareRow(name).locator(':scope > details > summary')
      const shareSummary = (name) => rowSummary(name).locator(':scope > .mesh-ui-muted')
      const stateBadge = (name, text) => rowSummary(name).getByText(text, { exact: true })
      const allPublic = (name) => shareRow(name).getByRole('checkbox', { name: 'All public functions', exact: true })
      const fnBox = (id) => page.getByRole('checkbox', { name: id, exact: true })
      // A closed row's box: with hidden ones allowed, the native input behind each box is found as well.
      const closedBox = (row, id) => row.getByRole('checkbox', { name: id, includeHidden: true }).and(page.locator('[role="checkbox"]'))
      const internals = (name) => shareRow(name).locator('details.mesh-ui-fns')
      const shareSwitch = (name) => page.getByRole('switch', { name: `Share ${name}`, exact: true })
      const otherShared = page.getByRole('list', { name: 'Other shared functions', exact: true })
      const notes = {
        all: 'Every public function is shared, including ones this worker registers later.',
        picked: 'Only the checked functions are shared. Functions this worker registers later are not; check All public functions to include them.',
      }
      // The vertical gap between two elements, in px.
      const gap = (above, below) => Promise.all([above.boundingBox(), below.boundingBox()]).then(([a, b]) => Math.round(b.y - (a.y + a.height)))
      // Page Save: only the edited basics change; every other key, templates included, is written back as read.
      const savePage = async (expected) => {
        const count = saved.length
        await button('Save').click()
        await expect.poll(() => saved.length).toBe(count + 1)
        await expect(saveBar).toHaveCount(0)
        assert.deepEqual(saved.at(-1).value, expected, 'configuration::set receives the stored entry with only the changed keys')
        return expected
      }
      // The hub pushes each tunnel change; nothing is clicked.
      const pushTo = (phase) => {
        tunnelPhase = phase
        pushStatus()
      }
      // One engine::on-functions-changed call, as the engine makes when a worker registers its functions.
      const pushFunctions = () => {
        assert(functionsObserver, 'the page observes engine::on-functions-changed')
        functionsObserver.socket.send(JSON.stringify({ type: 'invokefunction', invocation_id: randomUUID(), function_id: functionsObserver.frame.target.function_id,
          activation: { observer_id: functionsObserver.frame.id }, data: {} }))
      }
      // In real time, once: with nothing pushed, the page reads mesh::status no more.
      const idle = async (what) => {
        if (!timed) return
        const before = statusCalls()
        await delay(6000)
        assert.equal(statusCalls(), before, `${what} is not polled`)
      }
      const openPage = async () => {
        await page.goto(`${url}/#/worker/mesh/mesh-manager`)
        await expect(page.getByRole('group', { name: 'Mesh mode', exact: true })).toBeVisible()
      }
      if (!opaqueOnly && !focusOnly) {
        await page.goto(`${url}/#/worker/mesh/mesh-manager`)
        await expect(page.getByText('Loading machines and join instructions…')).toBeVisible()
        await capture('loading')
        await page.keyboard.press('Tab')
        await expect(button('Settings')).toBeFocused()
        mode = 'empty'; waiting.splice(0).forEach((answer) => answer())
        await expect(page.getByText('No machines joined', { exact: true })).toBeVisible()
        // With no address yet, the empty hub says what is missing and leads there.
        await expect(page.getByText('This hub has no address yet. Give it one under Hub address, then another engine can join.', { exact: true })).toBeVisible()
        await capture('empty')
        // The host paints a placeholder like a value: an empty field must read empty.
        assert.equal(await textbox('Public URL').getAttribute('placeholder'), null, 'Public URL has no placeholder')
        await button('Go to Hub address').click()
        await expect(page.getByRole('heading', { name: 'Hub address', exact: true })).toBeFocused()
        // The scroll padding that keeps focus clear of the save bar also brings a heading near the bottom up with its fields.
        await expect(page.getByRole('region', { name: 'Hub address', exact: true })).toBeInViewport({ ratio: 1 })
        await page.locator('.mesh-ui-main').evaluate((el) => el.scrollTo(0, 0))
        mode = 'error'; await button('Refresh').click()
        await expect(page.getByText('Could not load machines')).toBeVisible()
        // No address: the join section says what to do, not the hub's refusal with a Retry that cannot help.
        const noAddressLine = page.getByText('This hub has no address yet. Choose Public tunnel or set a Manual URL under Hub address. The hub URL and join code appear here once it has one.', { exact: true })
        await expect(noAddressLine).toBeVisible()
        await expect(page.getByText('Join instructions unavailable')).toHaveCount(0)
        await capture('error')
        mode = 'populated'; await button('Retry').first().click()
        await expect(page.getByRole('heading', { name: 'linux-workstation' })).toBeVisible()
        const card = (name) => page.getByRole('article', { name, exact: true })
        const workstation = card('linux-workstation')
        await expect(workstation.getByText('Online', { exact: true })).toBeVisible()
        await expect(card('archive-laptop').getByText('Offline', { exact: true })).toBeVisible()
        await expect(page.locator('.mesh-ui-node h3')).toHaveText(['gpu-box', 'linux-workstation', 'archive-laptop', 'travel-laptop'])
        // A narrow pane keeps the section title above the host's 16px field labels, and machine facts two to a row.
        assert.equal(await page.locator('#mesh-nodes-title').evaluate((el) => getComputedStyle(el).fontSize), viewport.width === 390 ? '16px' : '14px')
        const facts = await Promise.all([0, 1].map((i) => workstation.locator('.mesh-ui-details > div').nth(i).boundingBox()))
        assert.equal(Math.round(facts[0].y), Math.round(facts[1].y), 'two machine facts share a row')
        // Each machine shows what it shares: one row per worker with its function count, the functions behind it.
        const open = (scope, worker) => scope.locator('summary').filter({ has: page.getByText(worker, { exact: true }) }).click()
        await expect(workstation.getByText('shared · 2 functions', { exact: true })).toBeVisible()
        await expect(workstation.getByRole('list', { name: 'ide functions', exact: true })).toBeHidden()
        await open(workstation, 'ide')
        // ide's ids do not share a worker prefix, so none is said.
        await expect(workstation.getByText(/Ids start with/)).toHaveCount(0)
        await expect(workstation.getByRole('list', { name: 'ide functions', exact: true }).getByRole('listitem')).toHaveText([
          'coder::read-file Reads a file from the workspace', 'shell::exec',
        ])
        await expect(workstation.getByText('Reads a file from the workspace', { exact: true })).toBeVisible()
        const gpu = card('gpu-box')
        await open(gpu, 'browser')
        await open(gpu, 'image-resize')
        await open(gpu, 'shell')
        await expect(gpu.getByText('Ids start with browser::', { exact: true })).toBeVisible()
        const act = gpu.getByRole('list', { name: 'browser functions', exact: true }).getByRole('listitem')
        await expect(act).toHaveText([/^act Interact with the page/, 'chromium::install'])
        // A long description stays on one line.
        const [line, text] = await act.first().locator('span').evaluate((el) => [parseFloat(getComputedStyle(el).lineHeight) || 20, el.getBoundingClientRect().height])
        assert(text <= line * 1.5, `a function description takes one line (${text}px)`)
        await expect(gpu.getByRole('list', { name: 'image-resize functions', exact: true }).getByRole('listitem')).toHaveText([
          'image_resize::resize Resizes an image', 'image_resize::thumbnail',
        ])
        // Both machines share shell::exec: each list shows its own machine's description.
        await expect(gpu.getByRole('list', { name: 'shell functions', exact: true }).getByRole('listitem')).toHaveText(['exec Runs a command on the GPU box'])
        await expect(gpu.getByRole('list', { name: 'tmux functions', exact: true })).toHaveCount(0)
        await expect(gpu.getByRole('listitem').filter({ hasText: 'tmux' }).getByText('pending · No functions registered yet', { exact: true })).toBeVisible()
        await expect(card('archive-laptop').getByText('Not sharing any workers', { exact: true })).toBeVisible()
        const travel = card('travel-laptop')
        await expect(travel.getByRole('listitem').filter({ hasText: 'mesh-probe' }).getByText('Unavailable while the machine is offline', { exact: true })).toBeVisible()
        await expect(travel.getByText('mesh-probe::echo')).toHaveCount(0)
        // The hub keeps an offline machine's last state; showing "shared" would contradict the line above.
        await expect(travel.getByText('shared', { exact: true })).toHaveCount(0)
        const headings = await page.getByRole('heading', { level: 2 }).allTextContents()
        assert(headings.includes('Machines') && headings.indexOf('Machines') < headings.indexOf('Shared workers') && headings.indexOf('Shared workers') < headings.indexOf('Hub address'),
          'Machines, then Shared workers, then Hub address in hub mode')
        assert(!/hub::|peer::/.test(await page.evaluate(() => document.body.textContent)), 'no mesh prefix on the hub page')
        await capture('populated')
        // The hub has no public URL yet: no join code, and the machines stay listed.
        await expect(noAddressLine).toBeVisible()
        await expect(page.getByText('Join instructions unavailable')).toHaveCount(0)
        await expect(button('Copy Join code')).toHaveCount(0)
        await expect(button('Copy Hub URL')).toHaveCount(0)
        await expect(button('Generate new code')).toHaveCount(0)
        mode = 'long'; await button('Refresh').click()
        await expect(page.getByRole('heading', { name: longNodes[0].name })).toBeVisible()
        await open(page, 'worker-with-a-very-long-name')
        await expect(page.getByRole('list', { name: 'worker-with-a-very-long-name functions', exact: true }).getByRole('listitem')).toHaveText([`${longFunction.function_id} ${longFunction.description}`])
        await capture('long')
        // A failed function list loses only the descriptions: the hub's ids still show.
        mode = 'functions-error'; await button('Refresh').click()
        await open(workstation, 'ide')
        await expect(workstation.getByRole('list', { name: 'ide functions', exact: true }).getByRole('listitem')).toHaveText(['coder::read-file', 'shell::exec'])
        await expect(page.getByText(/Could not load functions/)).toHaveCount(0)
        // A refresh keeps an open worker open.
        mode = 'populated'; await button('Refresh').click()
        await expect(workstation.getByRole('list', { name: 'ide functions', exact: true })).toBeVisible()
        console.log(`PASS ${viewport.width}px ${theme}: loader, machine states, overflow, join refused without a public URL`)

        // Hub mode: the basics are on the page, client fields are not.
        mode = 'populated'
        await expect(page.getByRole('button', { name: 'Hub', exact: true })).toHaveAttribute('aria-pressed', 'true')
        await expect(page.getByText('This project is the hub. Other projects join it as clients; the hub and every machine can call the workers the others share.')).toBeVisible()
        await expect(page.getByRole('heading', { name: 'Hub address', exact: true })).toBeVisible()
        await expect(badge).toBeVisible()
        await expect(page.getByRole('group', { name: 'How machines reach this hub', exact: true })).toBeVisible()
        await expect(reach('Manual URL')).toHaveAttribute('aria-pressed', 'true')
        await expect(textbox('Public URL')).toHaveValue('')
        await expect(steps).toHaveCount(0)
        await expect(textbox('Hub URL')).toHaveCount(0)
        await expect(page.getByRole('heading', { name: 'Available from the mesh' })).toHaveCount(0)
        // The hub shares its own workers: the ones running on its engine, never the mesh's own or approval-gate.
        const hubShares = page.getByRole('region', { name: 'Shared workers', exact: true })
        await expect(hubShares.getByText('Nothing shared · joined machines call them by the same id in namespace hub', { exact: true })).toBeVisible()
        // One switch per worker this engine can share, internal-only ones included; none for the mesh's own, secrets,
        // approval-gate, the engine's own, a mirror or a machine bridge.
        const inventory = [['harness', '3 public · 2 internal'], ['ide', '1 public'], ['iii-telemetry', 'No public functions · 1 internal'], ['shell', '2 public'], ['state', '3 public · 2 internal']]
        await expect(hubShares.getByRole('switch')).toHaveCount(inventory.length)
        await expect(shareSwitch('mesh-mirror')).toHaveCount(0)
        for (const [name, line] of inventory) {
          await expect(shareSwitch(name)).not.toBeChecked()
          // Rows start closed, with what the worker registers.
          await expect(rowDetails(name)).not.toHaveAttribute('open', '')
          await expect(shareSummary(name)).toHaveText(line)
        }
        // Mounted but hidden, so find-in-page can open a closed row.
        await expect(closedBox(shareRow('shell'), 'shell::exec')).toHaveCount(1)
        await expect(closedBox(shareRow('shell'), 'shell::exec')).toBeHidden()
        // The picker replaced the free-text id.
        await expect(page.getByRole('textbox', { name: 'Function id' })).toHaveCount(0)
        await expect(page.getByRole('button', { name: 'Share function' })).toHaveCount(0)
        assert.deepEqual([...new Set(calls.filter((call) => call.id === 'engine::functions::list').map((call) => JSON.stringify(call.data)))], ['{"include_internal":true}'],
          'the page lists functions with their internal ones')
        // Only never-shared workers: nothing to offer, said so, and its Refresh reads again.
        mode = 'no-workers'; await button('Refresh').click()
        await expect(hubShares.getByText('No workers to share', { exact: true })).toBeVisible()
        await expect(hubShares.getByText('Start a worker in this project, then refresh.', { exact: true })).toBeVisible()
        await expect(hubShares.getByRole('switch')).toHaveCount(0)
        mode = 'populated'; await hubShares.getByRole('button', { name: 'Refresh', exact: true }).click()
        await expect(hubShares.getByRole('switch')).toHaveCount(inventory.length)
        await expect(hubShares.getByText('Every machine joined to this hub can call what you share.', { exact: true })).toBeVisible()
        await expect(saveBar).toHaveCount(0)
        await capture('hub')
        await textbox('Public URL').fill('https://mesh.example.com')
        await expect(saveBar).toContainText('Unsaved changes · applied within a few seconds')
        // The sticky save region is opaque, so what scrolls under it never shows through.
        const [regionFill, panelFill] = await page.locator('.mesh-ui-save').evaluate((el) => {
          const probe = el.appendChild(document.createElement('div'))
          probe.style.background = 'var(--color-panel)'
          const fills = [getComputedStyle(el).backgroundColor, getComputedStyle(probe).backgroundColor]
          probe.remove()
          return fills
        })
        assert.equal(regionFill, panelFill, 'the save region is painted with --color-panel')
        assert.notEqual(regionFill, 'rgba(0, 0, 0, 0)')
        await button('Discard').click()
        await expect(saveBar).toHaveCount(0)
        await expect(textbox('Public URL')).toHaveValue('')
        assert.equal(saved.length, 0, 'Discard writes nothing')

        // Public tunnel is one choice: it writes tunnel.enabled, and its steps show before the save. The hub cannot
        // call tunnel, which was never started: no entry, and the later steps wait.
        tunnelPhase = { state: 'unavailable', error: 'tunnel is not installed or not responding' }
        await reach('Public tunnel').click()
        await expect(reach('Public tunnel')).toHaveAttribute('aria-pressed', 'true')
        await expect(textbox('Public URL')).toHaveCount(0)
        await expect(saveBar).toContainText('Unsaved changes · applied within a few seconds')
        await expect(steps.getByRole('listitem')).toHaveCount(3)
        await expect(workerStep.getByText('Action needed', { exact: true })).toBeVisible()
        await expect(workerStep.getByText('Not installed in this project. It runs the tunnel.', { exact: true })).toBeVisible()
        await expect(setupStep.getByText('Install tunnel first.', { exact: true })).toBeVisible()
        await expect(setupStep.getByText('Waiting', { exact: true })).toBeVisible()
        await expect(setupStep.getByRole('button')).toHaveCount(0)
        await expect(tunnelLine.getByText('Save to start the tunnel.', { exact: true })).toBeVisible()
        // The steps are announced as the hub and tunnel move them along.
        await expect(steps).toHaveAttribute('aria-live', 'polite')
        await capture('tunnel-unsaved')
        // Installed before the save, the hub pushes nothing: tunnel registering its functions brings the read.
        await workerStep.getByRole('button', { name: 'Install tunnel', exact: true }).click()
        await inDialog('Install tunnel').click()
        await expect(workerStep.getByText('Installing… this list updates when tunnel starts.', { exact: true })).toBeVisible()
        tunnelWorkerConfig = structuredClone(tunnelWorkerInstalled)
        pushFunctions()
        await expect(workerStep.getByText('Done', { exact: true })).toBeVisible()
        await expect(setupStep.getByText('Install tunnel first.', { exact: true })).toHaveCount(0)
        await expect(saveBar).toContainText('Unsaved changes')
        // Back to never installed for the steps below.
        tunnelWorkerConfig = null
        // An edit made while the save is in flight is kept, and the page shows what it wrote before it reads again.
        hold = new Set(['configuration::set'])
        await button('Save').click()
        await expect.poll(() => held.length).toBe(1)
        await reach('Manual URL').click()
        await textbox('Public URL').fill('https://mesh.example.com')
        hold = new Set(['mesh::status', 'configuration::get'])
        release()
        // mesh::status and mesh's entry: tunnel has none to read until it is installed.
        await expect.poll(() => held.length).toBe(2)
        let stored = { ...initialConfig, tunnel: { enabled: true } }
        assert.deepEqual(saved.at(-1).value, stored, 'configuration::set receives the stored entry with only the changed keys')
        await expect(page.getByText('Settings saved.', { exact: true })).toBeAttached()
        await expect(reach('Manual URL')).toHaveAttribute('aria-pressed', 'true')
        await expect(badge).toHaveCount(0)
        await expect(textbox('Public URL')).toHaveValue('https://mesh.example.com')
        await expect(saveBar).toContainText('Unsaved changes · applied within a few seconds')
        hold = new Set()
        release()
        await button('Discard').click()
        await expect(saveBar).toHaveCount(0)
        await expect(badge).toHaveCount(0)
        await expect(reach('Public tunnel')).toHaveAttribute('aria-pressed', 'true')
        await expect(tunnelLine.getByText('Starts once the steps above are done.', { exact: true })).toBeVisible()
        await capture('tunnel-not-installed')
        // Install asks first; Compose then adds tunnel, and nothing is polled while it installs.
        await workerStep.getByRole('button', { name: 'Install tunnel', exact: true }).click()
        await expect(dialog.getByRole('heading', { name: 'Install tunnel?', exact: true })).toBeVisible()
        await inDialog('Install tunnel').click()
        await expect(dialog).toHaveCount(0)
        const add = calls.filter((call) => call.id === 'compose::add')
        assert.equal(add.length, 2, 'one install before the save, one after')
        assert.deepEqual(add[1].data.workers, ['tunnel'])
        assert.match(add[1].data.operation_id, /^mesh-install-tunnel-[0-9a-f]{8}$/)
        assert.notEqual(add[0].data.operation_id, add[1].data.operation_id)
        assert(!calls.some((call) => call.id === 'compose::operation'), 'the install is not followed by polling')
        await expect(workerStep.getByText('Installing… this list updates when tunnel starts.', { exact: true })).toBeVisible()
        await expect(workerStep.getByText('In progress', { exact: true })).toBeVisible()
        await expect(workerStep.getByRole('button')).toHaveCount(0)
        await expect(page.getByText('Installing tunnel. The steps update when it starts.', { exact: true })).toBeAttached()
        await capture('tunnel-installing')
        await idle('an install in progress')
        // tunnel starts with its manifest settings; the hub's push brings the next read.
        tunnelWorkerConfig = structuredClone(tunnelWorkerInstalled)
        pushTo({ state: 'unavailable', error: 'tunnel has no target "mesh"; add "mesh: http://127.0.0.1:49180" to its targets' })
        await expect(workerStep.getByText('Done', { exact: true })).toBeVisible()
        await expect(workerStep.getByText('Installed.', { exact: true })).toBeVisible()
        // An entry the page cannot read says why and offers no fix.
        mode = 'tunnel-read-error'; await button('Refresh').click()
        await expect(setupStep).toContainText('Could not read tunnel\'s settings: UNAVAILABLE: the configuration worker is not responding. Refresh to try again.')
        await expect(setupStep.getByRole('button')).toHaveCount(0)
        mode = 'populated'; await button('Refresh').click()
        // A templated listen address hides the port: the page explains instead of offering a fix.
        await expect(setupStep.getByText(/^The hub's listen address is \$\{MESH_LISTEN:0\.0\.0\.0:49180\}, so the page cannot tell its port\./)).toBeVisible()
        await expect(setupStep.getByRole('button')).toHaveCount(0)
        // Without a fix to offer, the hub's own words say what tunnel lacks.
        await expect(tunnelLine.getByText('The tunnel is unavailable: tunnel has no target "mesh"; add "mesh: http://127.0.0.1:49180" to its targets', { exact: true })).toBeVisible()
        await capture('tunnel-listen-template')
        // With a literal listen address the page offers the fix and says what it changes.
        config = { ...config, listen: '0.0.0.0:49180' }
        await button('Refresh').click()
        await expect(setupStep.getByText('tunnel needs a few settings for the mesh.', { exact: true })).toBeVisible()
        await capture('tunnel-setup-needed')
        await setupStep.getByRole('button', { name: 'Set up tunnel', exact: true }).click()
        await expect(dialog.getByRole('heading', { name: 'Set up tunnel for the mesh?', exact: true })).toBeVisible()
        await expect(dialog).toContainText('The Mesh page changes tunnel\'s settings and restarts it: use OpenTunnel instead of cloudflared;')
        // github's webhooks target moves with the provider: named, with what that breaks.
        await expect(dialog).toContainText('The webhooks target moves to OpenTunnel too, so its public URL changes. A worker that only accepts trycloudflare.com URLs stops receiving traffic until it is updated.')
        await capture('tunnel-setup-confirm')
        await inDialog('Cancel').click()
        await expect(dialog).toHaveCount(0)
        assert.equal(tunnelWorkerSaved.length, 0, 'a cancelled setup writes nothing')
        // The confirmed setup re-reads: a value that became raw since is not written.
        await setupStep.getByRole('button', { name: 'Set up tunnel', exact: true }).click()
        tunnelWorkerConfig = '${TUNNEL_WORKER_CONFIG}'
        await inDialog('Set up tunnel').click()
        await expect(dialog.getByRole('alert')).toContainText('tunnel\'s settings hold a raw value the page does not edit.')
        assert.equal(tunnelWorkerSaved.length, 0, 'a raw value is not written over')
        assert(!calls.some((call) => call.id === 'compose::restart' && call.data.container === 'tunnel'), 'nor is tunnel restarted')
        await page.keyboard.press('Escape')
        await expect(dialog).toHaveCount(0)
        // Settings that change while the confirmation is open are shown again, never written unconfirmed.
        tunnelWorkerConfig = structuredClone(tunnelWorkerInstalled)
        await button('Refresh').click()
        await setupStep.getByRole('button', { name: 'Set up tunnel', exact: true }).click()
        tunnelWorkerConfig = { ...structuredClone(tunnelWorkerInstalled), targets: { ...tunnelWorkerInstalled.targets, api: 'http://127.0.0.1:5000' } }
        await inDialog('Set up tunnel').click()
        await expect(dialog.getByRole('alert')).toContainText('tunnel\'s settings changed since this opened. Review the changes, then confirm again.')
        assert.equal(tunnelWorkerSaved.length, 0, 'a plan nobody confirmed is not written')
        await page.keyboard.press('Escape')
        await expect(dialog).toHaveCount(0)
        tunnelWorkerConfig = structuredClone(tunnelWorkerInstalled)
        await button('Refresh').click()
        // A failed restart stays in the dialog with its reason; the retry re-reads, finds the settings written and restarts.
        mode = 'tunnel-restart-error'
        await setupStep.getByRole('button', { name: 'Set up tunnel', exact: true }).click()
        await inDialog('Set up tunnel').click()
        await expect(dialog.getByRole('alert')).toContainText('compose could not restart tunnel')
        assert.equal(tunnelWorkerSaved.length, 1)
        assert.deepEqual(tunnelWorkerSaved[0].value, {
          ...tunnelWorkerInstalled, provider: 'opentunnel', targets: { webhooks: 'http://127.0.0.1:3112', mesh: 'http://127.0.0.1:49180' }, proxy_protocol: ['mesh'], startup_timeout_ms: 120000,
        }, 'tunnel keeps every other setting and target')
        await expect(dialog).toContainText('tunnel already has these settings. The Mesh page restarts it so it reads them.')
        mode = 'populated'
        await inDialog('Retry set up tunnel').click()
        await expect(dialog).toHaveCount(0)
        assert.equal(tunnelWorkerSaved.length, 1, 'the retry finds the settings written')
        const restarts = calls.filter((call) => call.id === 'compose::restart' && call.data.container === 'tunnel')
        assert.equal(restarts.length, 2)
        const written = calls.findIndex((call) => call.id === 'configuration::set' && call.data.id === TUNNEL_WORKER_ID)
        assert(written >= 0, 'tunnel settings are written')
        assert(calls.indexOf(restarts[0]) > written, 'tunnel restarts after its settings are written')
        await expect(page.getByText('tunnel is set up for the mesh and restarted.', { exact: true })).toBeAttached()
        await expect(setupStep.getByText('Done', { exact: true })).toBeVisible()
        await expect(setupStep.getByText('OpenTunnel carries the target mesh to this hub with each visitor\'s address.', { exact: true })).toBeVisible()
        // Until the hub hears tunnel start, it still reports the missing target: the page offers the restart that applies it.
        await expect(tunnelLine.getByText('tunnel has these settings but still runs without the target mesh. Restart it to apply them.', { exact: true })).toBeVisible()
        await expect(tunnelLine.getByRole('button', { name: 'Restart tunnel', exact: true })).toBeVisible()
        pushTo({ state: 'starting' })
        await expect(tunnelLine.getByText('Starting the tunnel… the first start can take up to two minutes.', { exact: true })).toBeVisible()
        await expect(tunnelLine.getByText('In progress', { exact: true })).toBeVisible()
        await capture('tunnel-starting')
        await idle('a tunnel that is still starting')
        assert.equal(statusObserver?.frame.source.args, undefined, 'mesh::on-status-changed takes no args')
        let before = statusCalls()
        pushTo({ state: 'ready', url: tunnelURL, proxy_protocol: 'v2' })
        await expect(tunnelLine.getByRole('button', { name: 'Copy Tunnel URL' })).toBeVisible()
        assert(statusCalls() > before, 'the pushed status change makes the page read mesh::status again, without a click')
        await expect(tunnelLine.locator('code')).toHaveText(tunnelURL)
        await expect(steps.getByText('Done', { exact: true })).toHaveCount(3)
        await expect(page.getByRole('region', { name: 'Hub address', exact: true }).locator('[role="list"] > :not([role="listitem"])')).toHaveCount(0)
        await tunnelLine.getByRole('button', { name: 'Copy Tunnel URL' }).click()
        assert.equal(await page.evaluate(() => navigator.clipboard.readText()), tunnelURL)
        // With the tunnel alone, the Hub URL another engine pastes is the hub's effective one, not the empty Public URL.
        await button('Copy Join code').click()
        await expect(button('Copy Join code')).toHaveText('Copied')
        assert.equal(await page.evaluate(() => navigator.clipboard.readText()), joinCode)
        await button('Copy Hub URL').click()
        await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(tunnelURL)
        await capture('tunnel-ready')
        pushTo({ state: 'reconnecting' })
        await expect(tunnelLine.getByText('Starting the tunnel… the first start can take up to two minutes.', { exact: true })).toBeVisible()
        pushTo({ state: 'unavailable', error: 'tunnel is not responding' })
        await expect(tunnelLine.getByText('The tunnel is unavailable: tunnel is not responding', { exact: true })).toBeVisible()
        await expect(tunnelLine.getByText('Action needed', { exact: true })).toBeVisible()
        await capture('tunnel-unavailable')
        // Installed, but the hub cannot call it: the first step offers a restart, and the tunnel waits for it.
        pushTo({ state: 'unavailable', error: 'tunnel is not installed or not responding' })
        await expect(workerStep.getByText('The hub cannot reach tunnel.', { exact: true })).toBeVisible()
        await expect(setupStep.getByText('Done', { exact: true })).toBeVisible()
        await expect(tunnelLine.getByText('Starts once the steps above are done.', { exact: true })).toBeVisible()
        await expect(tunnelLine.getByText('Waiting', { exact: true })).toBeVisible()
        const restartsBefore = calls.filter((call) => call.id === 'compose::restart' && call.data.container === 'tunnel').length
        await workerStep.getByRole('button', { name: 'Restart tunnel', exact: true }).click()
        await expect(dialog.getByRole('heading', { name: 'Restart tunnel?', exact: true })).toBeVisible()
        await inDialog('Restart tunnel').click()
        await expect(dialog).toHaveCount(0)
        assert.equal(calls.filter((call) => call.id === 'compose::restart' && call.data.container === 'tunnel').length, restartsBefore + 1)
        await expect(page.getByText('tunnel restarted.', { exact: true })).toBeAttached()
        await capture('tunnel-unreachable')
        pushTo({ state: 'failed', error: 'opentunnel relay unreachable' })
        await expect(tunnelLine.getByText('The tunnel failed: opentunnel relay unreachable', { exact: true })).toBeVisible()
        await expect(tunnelLine.getByText(/The tunnel is unavailable/)).toHaveCount(0)
        pushTo({ state: 'stopped' })
        await expect(tunnelLine.getByText('The tunnel is stopped.', { exact: true })).toBeVisible()
        await expect(reach('Public tunnel')).toHaveAttribute('aria-pressed', 'true')
        // Back to the templated listen address the form checks later.
        config = { ...config, listen: initialConfig.listen }
        // Manual turns the tunnel off with the Public URL it sets: the hub never holds both.
        await reach('Manual URL').click()
        await expect(steps).toHaveCount(0)
        await textbox('Public URL').fill('https://mesh.example.com')
        await expect(saveBar).toContainText('Unsaved changes · applied within a few seconds')
        stored = await savePage({ ...stored, tunnel: { enabled: false }, public_url: 'https://mesh.example.com' })
        await expect(page.getByRole('heading', { name: 'Connect another engine', exact: true })).toBeVisible()
        // Three steps, then what joining means.
        const connect = page.getByRole('region', { name: 'Connect another engine', exact: true })
        await expect(connect.getByRole('listitem')).toHaveCount(3)
        await expect(noAddressLine).toHaveCount(0)
        await expect(page.getByText(/A machine that joins can call every worker shared by this hub and by the other machines/)).toBeVisible()
        await button('Copy Hub URL').click()
        await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('https://mesh.example.com')
        await capture('connect')
        // An empty hub with an address points at its join code.
        mode = 'empty'; await button('Refresh').click()
        await expect(page.getByText('Open Mesh on another engine, choose Client, and paste this hub\'s URL and join code.', { exact: true })).toBeVisible()
        await button('Show join code').click()
        await expect(page.getByRole('heading', { name: 'Connect another engine', exact: true })).toBeFocused()
        // With an address, a join code the hub cannot give is an error with a Retry.
        mode = 'error'; await button('Refresh').click()
        await expect(connect.getByText('Join instructions unavailable', { exact: true })).toBeVisible()
        mode = 'populated'; await connect.getByRole('button', { name: 'Retry', exact: true }).click()
        await expect(connect.getByText('Join instructions unavailable')).toHaveCount(0)
        await expect(button('Copy Join code')).toBeVisible()
        // A new code replaces the old one before the page reads again, and is announced.
        const joinValue = page.locator('.mesh-ui-copy').filter({ has: button('Copy Join code') }).locator('code')
        const oldCode = joinCode
        await expect(joinValue).toHaveText(oldCode)
        hold = new Set(['mesh::join::cycle'])
        await button('Generate new code').click()
        await expect(button('Generating…')).toBeDisabled()
        hold = new Set(['mesh::join::code'])
        release()
        assert.notEqual(joinCode, oldCode, 'mesh::join::cycle returns a new code')
        await expect(joinValue).toHaveText(joinCode)
        await expect(page.getByText('New join code ready. The old code no longer works.', { exact: true })).toBeAttached()
        hold = new Set()
        release()
        await expect(button('Generate new code')).toBeEnabled()
        await expect(joinValue).toHaveText(joinCode)
        // A failed cycle keeps the code and says why; the next one clears the error.
        const kept = joinCode
        mode = 'cycle-error'
        await button('Generate new code').click()
        await expect(page.getByText('Could not generate a new code', { exact: true })).toBeVisible()
        await expect(page.getByText(/The hub could not store a new code\./)).toBeVisible()
        await expect(joinValue).toHaveText(kept)
        await capture('cycle-error')
        mode = 'populated'
        await button('Generate new code').click()
        await expect(page.getByText('Could not generate a new code', { exact: true })).toHaveCount(0)
        await expect(joinValue).toHaveText(joinCode)
        assert.notEqual(joinCode, kept, 'the next cycle returns a new code')
        // A machine that joins with the shown code spends it: the hub's node event makes the page read the replacement.
        assert.deepEqual(nodeObserver?.frame.source.args, {}, 'the hub page observes every node change')
        const spent = joinCode
        joinCode = newCode()
        nodeObserver.socket.send(JSON.stringify({ type: 'invokefunction', invocation_id: randomUUID(), function_id: nodeObserver.frame.target.function_id,
          activation: { observer_id: nodeObserver.frame.id }, data: { name: 'new-box', event: 'joined', at: new Date().toISOString() } }))
        await expect(joinValue).toHaveText(joinCode)
        assert.notEqual(joinCode, spent)
        // Remove asks first, says what it does, and a cancel calls nothing.
        const removeButton = card('archive-laptop').getByRole('button', { name: 'Remove archive-laptop', exact: true })
        await removeButton.click()
        await expect(dialog.getByRole('heading', { name: 'Remove archive-laptop?', exact: true })).toBeVisible()
        await expect(dialog).toContainText('cannot reconnect with its current keys')
        await expect(dialog).toContainText('loses access to everything shared')
        await expect(dialog).toContainText('The join code is replaced')
        await capture('remove-confirm')
        await inDialog('Cancel').click()
        await expect(dialog).toHaveCount(0)
        assert(!calls.some((call) => call.id === 'mesh::nodes::remove'), 'a cancelled removal calls nothing')
        // A failed removal stays in the dialog with its reason; the retry removes the machine and shows the hub's new code.
        mode = 'remove-error'
        await removeButton.click()
        await inDialog('Remove machine').click()
        await expect(dialog.getByRole('alert')).toContainText('The hub could not save its state.')
        await expect(page.locator('.mesh-ui-node')).toHaveCount(4)
        mode = 'populated'
        hold = new Set(['mesh::nodes::remove'])
        await inDialog('Retry remove machine').click()
        await expect(inDialog('Removing…')).toBeDisabled()
        const beforeRemoval = joinCode
        hold = new Set()
        release()
        await expect(dialog).toHaveCount(0)
        await expect(card('archive-laptop')).toHaveCount(0)
        await expect(page.locator('.mesh-ui-node h3')).toHaveText(['gpu-box', 'linux-workstation', 'travel-laptop'])
        assert.deepEqual(calls.findLast((call) => call.id === 'mesh::nodes::remove').data, { name: 'archive-laptop' })
        assert.notEqual(joinCode, beforeRemoval, 'a removal replaces the join code')
        await expect(joinValue).toHaveText(joinCode)
        await expect(page.getByText('Removed archive-laptop. The join code was replaced.', { exact: true })).toBeAttached()
        // An entry written before the choice, with both a tunnel and a Public URL, reads as Manual: the hub uses the URL.
        config = { ...stored, tunnel: { enabled: true } }
        stored = structuredClone(config)
        await button('Refresh').click()
        await expect(reach('Manual URL')).toHaveAttribute('aria-pressed', 'true')
        await expect(textbox('Public URL')).toHaveValue('https://mesh.example.com')
        await expect(steps).toHaveCount(0)
        await expect(saveBar).toHaveCount(0)
        await capture('tunnel-legacy-both')
        // Emptying the Public URL keeps the stored choice, and the field stays under the cursor.
        await textbox('Public URL').fill('')
        await expect(reach('Manual URL')).toHaveAttribute('aria-pressed', 'true')
        await expect(textbox('Public URL')).toBeFocused()
        await expect(steps).toHaveCount(0)
        // Untouched, the choice writes nothing: a Public URL edit keeps tunnel.enabled as stored.
        await textbox('Public URL').fill('https://edge.example.com')
        stored = await savePage({ ...stored, public_url: 'https://edge.example.com' })
        // Touched, Manual writes the tunnel off and keeps the stored Public URL.
        await reach('Public tunnel').click()
        await expect(textbox('Public URL')).toHaveCount(0)
        await expect(tunnelLine.getByText('Save to start the tunnel.', { exact: true })).toBeVisible()
        await reach('Manual URL').click()
        await expect(textbox('Public URL')).toHaveValue('https://edge.example.com')
        stored = await savePage({ ...stored, tunnel: { enabled: false } })
        await expect(badge).toHaveCount(0)
        // A hub share writes the top-level share, warns about a command runner, and follows what the hub pushes.
        await hubShares.getByRole('switch', { name: 'Share shell', exact: true }).click()
        // Switched on, the row opens on its picker with every public function checked, and focus stays on the switch.
        await expect(shareSwitch('shell')).toBeFocused()
        await expect(rowDetails('shell')).toHaveAttribute('open', '')
        await expect(allPublic('shell')).toBeChecked()
        for (const id of ['shell::exec', 'shell::spawn']) await expect(fnBox(id)).toBeChecked()
        await expect(shareSummary('shell')).toHaveText('All public · 2')
        await expect(shareRow('shell').getByText(notes.all, { exact: true })).toBeVisible()
        await expect(hubShares.getByText('shell can run commands on this hub', { exact: true })).toBeVisible()
        // The audience is said above the choice, 12px from the list.
        assert.equal(await gap(hubShares.locator(':scope > *').filter({ hasText: 'shell can run commands on this hub' }), hubShares.locator('.mesh-ui-share')), 12,
          'the risk panel and the share list are 12px apart')
        await expect(hubShares.getByText('Every machine joined to this hub can call shared workers, and nothing asks here first, so sharing these gives each of them remote code execution with this project\'s access.', { exact: true })).toBeVisible()
        await expect(hubShares.getByText('Every machine joined to this hub can call what you share.')).toHaveCount(0)
        await expect(shareRow('shell').getByText('not saved yet', { exact: true })).toBeVisible()
        applied = config
        stored = await savePage({ ...stored, share: ['shell'] })
        await expect(shareRow('shell').getByText('applying…', { exact: true })).toBeVisible()
        applied = null
        pushStatus()
        await expect(shareRow('shell').getByText('shared', { exact: true })).toBeVisible()
        await expect(stateBadge('shell', 'shared')).toHaveAttribute('data-badge-variant', 'ok')
        await expect(hubShares.getByText('1 shared · joined machines call them by the same id in namespace hub', { exact: true })).toBeVisible()
        // The open row lists the worker's local functions, all checked under All public functions.
        await expect(hubShares.getByRole('list', { name: 'shell public functions', exact: true }).locator('code')).toHaveText(['shell::exec', 'shell::spawn'])
        await expect(hubShares.getByRole('list', { name: 'shell public functions', exact: true }).getByRole('checkbox', { checked: true })).toHaveCount(2)
        await capture('hub-shared')
        // A state the hub cannot share in, with what to do, and a machine left out of the catalog on its own card.
        hubExtra = { shared: [{ worker: 'shell', state: 'too large', functions: [] }], catalog_skipped: ['gpu-box'] }
        pushStatus()
        await expect(stateBadge('shell', 'too large')).toHaveAttribute('data-badge-variant', 'alert')
        const tooLargeHelp = shareRow('shell').getByText('Too many functions to share.', { exact: true })
        await expect(tooLargeHelp).toBeVisible()
        // In an open row the help sits right under the badge it explains, above the functions.
        assert(await gap(rowSummary('shell'), tooLargeHelp) <= 16, 'the help line follows the summary of an open row')
        await expect(card('gpu-box').getByText('gpu-box shares more than the mesh carries; other machines cannot call it.', { exact: true })).toBeVisible()
        await expect(page.getByText(/shares more than the mesh carries/)).toHaveCount(1)
        await capture('hub-share-too-large')
        // Namespaces cannot collide the way prefixes did: an old hub's "name conflict" is a plain state with no advice.
        hubExtra = { shared: [{ worker: 'shell', state: 'name conflict', functions: [] }] }
        pushStatus()
        await expect(stateBadge('shell', 'name conflict')).toHaveAttribute('data-badge-variant', 'default')
        await expect(shareRow('shell').getByText(/A machine has the name/)).toHaveCount(0)
        await expect(page.getByText(/shares more than the mesh carries/)).toHaveCount(0)
        hubExtra = {}
        pushStatus()
        await expect(shareRow('shell').getByText('shared', { exact: true })).toBeVisible()
        await expect(shareRow('shell').getByText('Too many functions to share.')).toHaveCount(0)
        // The picker. Switched on, a worker shares all its public functions; its internal ones stay closed and unchecked.
        const longId = longLocal.function_id
        await shareSwitch('state').click()
        await expect(shareSwitch('state')).toBeFocused()
        await expect(allPublic('state')).toBeChecked()
        for (const id of ['state::get', 'state::set', longId]) await expect(fnBox(id)).toBeChecked()
        await expect(internals('state')).not.toHaveAttribute('open', '')
        for (const id of ['state::on-config-change', 'harness::state::get']) await expect(closedBox(shareRow('state'), id)).not.toBeChecked()
        await expect(shareSummary('state')).toHaveText('All public · 3')
        await expect(stateBadge('state', 'not saved yet')).toBeVisible()
        // Tab never leaves the focused control under the sticky save region.
        await page.locator('.mesh-ui-main').evaluate((el) => el.scrollTo(0, 0))
        await shareSwitch('harness').focus()
        for (let i = 0; i < 40 && !(await button('Discard').evaluate((el) => el === document.activeElement)); i++) {
          const [bottom, top] = await page.evaluate(() => [document.activeElement.getBoundingClientRect().bottom, document.querySelector('.mesh-ui-save').getBoundingClientRect().top])
          assert(bottom <= top + 1, `the focused control stays above the save region (${bottom} > ${top})`)
          await page.keyboard.press('Tab')
        }
        await expect(button('Discard')).toBeFocused()
        await shareSwitch('state').focus()
        // The header box is the one bulk control, described by the note under it, in a group named for its worker.
        await expect(allPublic('state')).toHaveAccessibleDescription(notes.all)
        await expect(hubShares.getByRole('group', { name: 'state functions', exact: true })).toBeVisible()
        // In a narrow pane a description wraps under its function's id, not under the checkbox.
        const getRow = hubShares.getByRole('list', { name: 'state public functions', exact: true }).getByRole('listitem').filter({ has: fnBox('state::get') })
        const [idBox, descBox] = await Promise.all([getRow.locator('code').boundingBox(), getRow.locator(':scope > .mesh-ui-muted').boundingBox()])
        if (viewport.width === 390) assert.equal(Math.round(descBox.x), Math.round(idBox.x), 'a description lines up with its id')
        await fnBox(longId).evaluate((el) => el.scrollIntoView({ block: 'center' }))
        await capture('hub-picker')
        stored = await savePage({ ...stored, share: ['shell', 'state'] })
        // Unchecking one turns all public into the other ids, a fixed list: the header box is mixed and the note says so.
        await fnBox('state::get').click()
        await expect(fnBox('state::get')).toBeFocused()
        await expect(allPublic('state')).toBeChecked({ indeterminate: true })
        await expect(shareSummary('state')).toHaveText('2 of 3 public')
        await expect(shareRow('state').getByText(notes.picked, { exact: true })).toBeVisible()
        await expect(allPublic('state')).toHaveAccessibleDescription(notes.picked)
        await fnBox(longId).evaluate((el) => el.scrollIntoView({ block: 'center' }))
        await capture('hub-picker-picked')
        stored = await savePage({ ...stored, share: ['shell', 'state::set', longId].sort() })
        // Off removes every entry of the worker until the save; on again restores the saved picks, not all public.
        await shareSwitch('state').click()
        await expect(stateBadge('state', 'shared until you save')).toBeVisible()
        await expect(fnBox('state::set')).not.toBeChecked()
        await shareSwitch('state').click()
        await expect(shareSummary('state')).toHaveText('2 of 3 public')
        await expect(allPublic('state')).toBeChecked({ indeterminate: true })
        await expect(saveBar).toHaveCount(0)
        // Every public function picked one by one stays a fixed list: the page never widens it to the worker entry.
        await fnBox('state::get').click()
        await expect(shareSummary('state')).toHaveText('3 of 3 public')
        await expect(allPublic('state')).toBeChecked({ indeterminate: true })
        // An internal function is shared by its id alone, beside the public picks.
        await internals('state').locator('summary').click()
        await expect(internals('state').locator('summary')).toHaveText('Internal functions 2')
        await expect(hubShares.getByRole('list', { name: 'state internal functions', exact: true })).toBeVisible()
        await fnBox('state::on-config-change').click()
        await expect(shareSummary('state')).toHaveText('3 of 3 public + 1 internal')
        await expect(internals('state').locator('summary > .mesh-ui-muted')).toHaveText('1 of 2 shared')
        // Saved and not applied yet, a picked function says so on its own row.
        applied = config
        stored = await savePage({ ...stored, share: ['shell', 'state::get', 'state::on-config-change', 'state::set', longId].sort() })
        await expect(hubShares.getByRole('list', { name: 'state internal functions', exact: true }).getByRole('listitem')
          .filter({ has: fnBox('state::on-config-change') }).getByText('applying…', { exact: true })).toBeVisible()
        applied = null
        pushStatus()
        await expect(stateBadge('state', 'shared')).toBeVisible()
        // The mixed header box shares all public again: the worker entry alone, internal ids kept.
        await allPublic('state').click()
        await expect(allPublic('state')).toBeChecked()
        await expect(shareSummary('state')).toHaveText('All public · 3 + 1 internal')
        stored = await savePage({ ...stored, share: ['shell', 'state', 'state::on-config-change'] })
        // Cleared, the header box leaves no public entry; the switch stays on while an internal function is picked.
        await allPublic('state').click()
        for (const id of ['state::get', 'state::set', longId]) await expect(fnBox(id)).not.toBeChecked()
        await expect(shareSummary('state')).toHaveText('1 of 2 internal')
        await expect(shareSwitch('state')).toBeChecked()
        await fnBox('state::on-config-change').click()
        await expect(shareSwitch('state')).not.toBeChecked()
        await expect(shareSummary('state')).toHaveText('3 public · 2 internal')
        stored = await savePage({ ...stored, share: ['shell'] })
        // A function whose prefix runs commands is marked under a worker that does not, and the headline names its id.
        const sessionValue = hubShares.getByRole('list', { name: 'state internal functions', exact: true }).getByRole('listitem').filter({ has: fnBox('harness::state::get') })
        await expect(sessionValue.getByText('runs commands', { exact: true })).toBeVisible()
        await fnBox('harness::state::get').click()
        await expect(hubShares.getByText('harness::state::get, shell can run commands on this hub', { exact: true })).toBeVisible()
        await fnBox('harness::state::get').click()
        await expect(saveBar).toHaveCount(0)
        // From the keyboard a summary opens its row; a function checked there turns the switch on, and any number of
        // harness ids name harness once.
        await rowSummary('harness').focus()
        await page.keyboard.press('Enter')
        await expect(rowDetails('harness')).toHaveAttribute('open', '')
        await fnBox('harness::run').click()
        await expect(shareSwitch('harness')).toBeChecked()
        await expect(shareSummary('harness')).toHaveText('1 of 3 public')
        for (const id of ['harness::sessions::list', 'harness::stop']) await fnBox(id).click()
        await internals('harness').locator('summary').click()
        for (const id of ['harness::send', 'harness::turn']) await fnBox(id).click()
        await expect(shareSummary('harness')).toHaveText('3 of 3 public + 2 internal')
        await expect(hubShares.getByText('harness, shell can run commands on this hub', { exact: true })).toBeVisible()
        await button('Discard').click()
        await expect(shareSwitch('harness')).not.toBeChecked()
        // An id belongs to the worker that registers it: coder::read-file sits under ide and warns as ide.
        await rowSummary('ide').click()
        await fnBox('coder::read-file').click()
        await expect(stateBadge('ide', 'not saved yet')).toBeVisible()
        await expect(hubShares.getByText('ide, shell can run commands on this hub', { exact: true })).toBeVisible()
        stored = await savePage({ ...stored, share: ['coder::read-file', 'shell'] })
        await expect(stateBadge('ide', 'shared')).toHaveAttribute('data-badge-variant', 'ok')
        await fnBox('coder::read-file').click()
        await expect(stateBadge('ide', 'shared until you save')).toBeVisible()
        stored = await savePage({ ...stored, share: ['shell'] })
        // A saved id no listed worker registers, and a stopped worker's name: both stay, with their state, to be turned off.
        stored = { ...stored, share: ['cron', 'shell', 'tmux::send-keys'] }
        config = structuredClone(stored)
        await button('Refresh').click()
        const orphan = otherShared.getByRole('checkbox', { name: 'tmux::send-keys', exact: true })
        await expect(orphan).toBeChecked()
        await expect(otherShared.getByText('not running', { exact: true })).toHaveAttribute('data-badge-variant', 'warn')
        await expect(otherShared.getByText('runs commands', { exact: true })).toBeVisible()
        await expect(hubShares.getByText('No worker listed above registers these now. Each is shared again when its worker registers it. Uncheck one to stop sharing it.', { exact: true })).toBeVisible()
        await expect(hubShares.getByText('shell, tmux::send-keys can run commands on this hub', { exact: true })).toBeVisible()
        await expect(shareSwitch('cron')).toBeChecked()
        await expect(shareSummary('cron')).toHaveText('No functions registered')
        await expect(stateBadge('cron', 'not running')).toHaveAttribute('data-badge-variant', 'warn')
        await expect(shareRow('cron').getByText('No running worker registers a public function under this name. Sharing starts when one does.', { exact: true })).toBeVisible()
        await expect(hubShares.getByText('3 shared · joined machines call them by the same id in namespace hub', { exact: true })).toBeVisible()
        // A refresh keeps open rows open.
        await expect(rowDetails('state')).toHaveAttribute('open', '')
        await otherShared.evaluate((el) => el.scrollIntoView({ block: 'center' }))
        await capture('share-orphan')
        // Without the function list, saved shares still show; Retry brings the picker back.
        mode = 'functions-error'; await button('Refresh').click()
        await expect(hubShares.getByText('Could not list this engine\'s functions', { exact: true })).toBeVisible()
        await expect(hubShares.getByText(/Engine function list is unavailable\./)).toBeVisible()
        await expect(orphan).toBeChecked()
        await expect(shareSwitch('shell')).toBeChecked()
        await expect(hubShares.getByText(/No worker listed above registers these now/)).toHaveCount(0)
        // The page could not list functions, so it claims none for a saved worker: no inventory line, open or closed.
        await expect(rowDetails('shell')).toHaveAttribute('open', '')
        await expect(shareSummary('shell')).toHaveCount(0)
        await expect(shareRow('shell').getByText(/No functions registered/)).toHaveCount(0)
        mode = 'populated'; await hubShares.getByRole('button', { name: 'Retry', exact: true }).click()
        await expect(hubShares.getByText('Could not list this engine\'s functions')).toHaveCount(0)
        await expect(hubShares.getByRole('switch')).toHaveCount(inventory.length + 1)
        // Unchecked, the orphan is shared until the save, then gone; so is the stopped worker switched off.
        await orphan.click()
        await expect(otherShared.getByText('shared until you save', { exact: true })).toBeVisible()
        await shareSwitch('cron').click()
        await expect(stateBadge('cron', 'shared until you save')).toBeVisible()
        stored = await savePage({ ...stored, share: ['shell'] })
        await expect(otherShared).toHaveCount(0)
        await expect(shareSwitch('cron')).toHaveCount(0)
        // A hand-ordered stored list: off then on again is no change, though every write sorts.
        config = { ...stored, share: ['shell', 'harness'] }
        await button('Refresh').click()
        await expect(shareSwitch('harness')).toBeChecked()
        await shareSwitch('shell').click()
        await shareSwitch('shell').click()
        await expect(shareSwitch('shell')).toBeChecked()
        await expect(saveBar).toHaveCount(0)
        // Back to the list stored below, so the kept edit matches it after the next read.
        await shareSwitch('harness').click()
        // A worker entry shares its public ids too: one under a command runner's prefix raises the headline by that id.
        config = structuredClone(stored)
        extraLocal = [{ function_id: 'tmux::send-keys', worker_name: 'cron' }]
        await button('Refresh').click()
        await shareSwitch('cron').click()
        await expect(hubShares.getByText('shell, tmux::send-keys can run commands on this hub', { exact: true })).toBeVisible()
        await shareSwitch('cron').click()
        extraLocal = []
        await button('Refresh').click()
        await expect(shareSwitch('cron')).toHaveCount(0)
        await expect(saveBar).toHaveCount(0)
        // A template that expands to nothing leaves the hub without an address: the page follows what the hub reports.
        config = { ...stored, public_url: '${MESH_PUBLIC_URL:}' }
        await button('Refresh').click()
        await expect(textbox('Public URL')).toHaveValue('${MESH_PUBLIC_URL:}')
        await expect(badge).toBeVisible()
        // A templated Public URL that expands to nothing beside the tunnel reads as Public tunnel: the hub uses the tunnel.
        config = { ...config, tunnel: { enabled: true } }
        tunnelPhase = { state: 'starting' }
        await button('Refresh').click()
        await expect(reach('Public tunnel')).toHaveAttribute('aria-pressed', 'true')
        await expect(tunnelLine.getByText('Starting the tunnel… the first start can take up to two minutes.', { exact: true })).toBeVisible()
        await expect(badge).toHaveCount(0)
        pushTo({ state: 'ready', url: tunnelURL })
        await expect(tunnelLine.locator('code')).toHaveText(tunnelURL)
        // The Hub URL is what the hub expanded, never the template.
        await button('Copy Hub URL').click()
        await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(tunnelURL)
        // A raw root belongs to the configuration form: the page never writes its basics over it.
        config = structuredClone(stored)
        await button('Refresh').click()
        await expect(reach('Manual URL')).toHaveAttribute('aria-pressed', 'true')
        await reach('Public tunnel').click()
        config = '${MESH_CONFIG}'
        const writes = saved.length
        await button('Save').click()
        await expect(page.getByText('Could not save', { exact: true })).toBeVisible()
        await expect(page.getByText('The mesh settings are one raw value', { exact: true })).toBeVisible()
        assert.equal(saved.length, writes, 'a raw root is never overwritten by the page')
        await expect(reach('Public tunnel')).toHaveCount(0)
        await expect(page.getByRole('group', { name: 'Mesh mode' })).toHaveCount(0)
        await expect(saveBar).toHaveCount(0)
        await capture('raw-root')
        config = structuredClone(stored)
        await button('Refresh').click()
        await expect(page.getByText('Could not save', { exact: true })).toBeVisible()
        await button('Discard').click()
        // Discard also clears a failure: it no longer describes anything on the page.
        await expect(page.getByText('Could not save', { exact: true })).toHaveCount(0)
        await expect(reach('Manual URL')).toHaveAttribute('aria-pressed', 'true')
        console.log(`PASS ${viewport.width}px ${theme}: hub basics, discard, save writes only changed keys and keeps edits typed meanwhile, Public tunnel or Manual URL, tunnel steps not installed, installed before the save, installing, templated listen, unreadable tunnel settings, set up after a confirmation refused over a raw value and with a failed restart retried, restart offered when unreachable, starting and ready, a legacy entry with both reads as Manual, every tunnel state pushed by the hub, new join code shown and announced, failed cycle keeps the code, a join shows the replacement code, a machine is removed after a confirmation, hub shares saved, applying and pushed with their warning, conflict, size and skipped-machine lines, templated address, raw root refused${timed ? ', nothing polled' : ''}`)

        // The configuration form holds only the advanced settings.
        await button('Settings').click()
        await expect(page).toHaveURL(/#\/configuration\/workers\/mesh-lab$/)
        await expect(page.getByText('Mode, hub address, join code and shared workers are set on the Mesh page. These are the advanced settings.')).toBeVisible()
        for (const label of ['Listen address', 'Gateway port', 'Proxy URL', 'STUN port']) await expect(textbox(label)).toBeVisible()
        await expect(textbox('Public URL')).toHaveCount(0)
        await expect(textbox('Hub URL')).toHaveCount(0)
        await expect(page.getByRole('group', { name: 'Mesh mode' })).toHaveCount(0)
        await expect(reach('Public tunnel')).toHaveCount(0)
        const proxyUrl = textbox('Proxy URL')
        await proxyUrl.fill('ws://127.0.0.1:49201')
        await expect(button('Save changes')).toBeEnabled()
        await expect(button('Reset')).toBeVisible()
        await button('Reset').click()
        await expect(proxyUrl).toHaveValue(initialConfig.proxy_url)
        await textbox('Gateway port').fill('0')
        await expect(button('Save changes')).toBeDisabled()
        await textbox('Gateway port').fill('49135')
        await page.getByText('Advanced networking', { exact: true }).click()
        await page.getByRole('region', { name: 'Trusted proxies', exact: true }).getByRole('button', { name: 'Add item' }).click()
        await textbox('Trusted proxies 1').fill('127.0.0.1/32')
        for (const retired of ['Machine workers', 'Shared drives', 'Machine links']) await expect(page.getByText(retired, { exact: true })).toHaveCount(0)
        await capture('configuration')
        const count = saved.length
        await button('Save changes').click()
        await expect.poll(() => saved.length).toBe(count + 1)
        await expect(button('Save changes')).toHaveCount(0)
        assert.equal(saved.at(-1).value.listen, initialConfig.listen, 'unrelated environment template preserved')
        assert.equal(saved.at(-1).value.public_url, stored.public_url, 'page basics survive a form save')
        assert.deepEqual(saved.at(-1).value.tunnel, stored.tunnel)
        assert.deepEqual(saved.at(-1).value.trusted_proxies, ['127.0.0.1/32'])
        assert.deepEqual([saved.at(-1).value.links, saved.at(-1).value.nodes, saved.at(-1).value.drives], [[], {}, {}], 'retired keys pass through a form save')
        stored = saved.at(-1).value
        console.log(`PASS ${viewport.width}px ${theme}: advanced-only form, host validation/save/reset, templates, trusted proxy edit, retired keys kept`)

        // Client mode: hub fields go away, client fields and the share list appear, and a restart applies it.
        // The page is not re-read on return, so its Save must not write back the entry it loaded before the form saved.
        await openPage()
        await page.getByRole('button', { name: 'Client', exact: true }).click()
        await expect(page.getByText('This project joins another project\'s hub. It shares the workers you pick below and can call what the hub and other machines share.')).toBeVisible()
        await expect(page.getByRole('heading', { name: 'Hub address' })).toHaveCount(0)
        await expect(reach('Public tunnel')).toHaveCount(0)
        await expect(textbox('Public URL')).toHaveCount(0)
        await expect(page.getByRole('heading', { name: 'Machines', exact: true })).toHaveCount(0)
        await expect(page.getByRole('heading', { name: 'Hub connection', exact: true })).toBeVisible()
        await expect(page.locator('[data-field="client.join"]')).toHaveCount(1)
        await expect(page.getByRole('heading', { name: 'Shared workers', exact: true })).toBeVisible()
        await expect(page.getByRole('switch', { name: 'Share shell', exact: true })).not.toBeChecked()
        await expect(page.getByRole('switch', { name: 'Share state', exact: true })).not.toBeChecked()
        for (const never of ['mesh', 'secrets', 'approval-gate']) await expect(page.getByRole('switch', { name: `Share ${never}` })).toHaveCount(0)
        await expect(page.getByText('The hub project and every machine joined to the hub can call what you share.', { exact: true })).toBeVisible()
        // Nothing runs as a client yet, so nothing is available from the mesh.
        const remoteList = page.getByRole('region', { name: 'Available from the mesh', exact: true })
        await expect(remoteList.getByText('Shown once this machine is connected', { exact: true })).toBeVisible()
        await expect(saveBar).toContainText('Unsaved changes · applied after a restart')
        await textbox('Hub URL').fill('https://hub.example.com')
        // Refused as well: names the hub would change (a hyphen at the end or next to another).
        for (const bad of ['Bad Name', 'work-', 'a--b']) {
          await textbox('Machine name').fill(bad)
          await expect(page.getByText('Use lowercase letters, digits and single hyphens, starting with a letter and not ending with a hyphen.')).toBeVisible()
          await expect(button('Save')).toBeDisabled()
        }
        await textbox('Machine name').fill('laptop')
        await expect(button('Save')).toBeEnabled()
        await page.getByRole('switch', { name: 'Share shell', exact: true }).click()
        await expect(page.getByText('shell can run commands on this machine', { exact: true })).toBeVisible()
        await expect(page.getByText('The hub project and every machine joined to the hub can call shared workers, and nothing asks here first, so sharing these gives all of them remote code execution here.', { exact: true })).toBeVisible()
        // "not saved yet" means only that the form differs from the stored entry.
        await expect(shareRow('shell').getByText('not saved yet', { exact: true })).toBeVisible()
        for (const field of ['Hub URL', 'Machine name']) assert.equal(await textbox(field).getAttribute('placeholder'), null, `${field} has no placeholder`)
        // Discard and Save stay together, the message on its own line in a narrow pane.
        const [discardBox, saveBox] = await Promise.all([button('Discard').boundingBox(), button('Save').boundingBox()])
        assert.equal(Math.round(discardBox.y), Math.round(saveBox.y), 'Discard and Save share a row')
        await capture('client')
        stored = await savePage({ ...stored, mode: 'client', client: { hub_url: 'https://hub.example.com', name: 'laptop', share: ['shell'] } })
        await expect(page.getByText('Restart the mesh worker to switch to client mode', { exact: true })).toBeVisible()
        // Saved, and the worker still runs as a hub: the share waits for the restart, it is not "not saved".
        await expect(shareRow('shell').getByText('starts after the restart', { exact: true })).toBeVisible()
        await expect(page.getByText('not saved yet')).toHaveCount(0)
        await button('Restart mesh').click()
        await expect(page.getByText('Restart the mesh worker to switch to client mode')).toHaveCount(0)
        assert(calls.some((call) => call.id === 'compose::restart'), 'Restart mesh calls compose::restart')
        await expect(page.getByRole('region', { name: 'Hub connection' }).getByText('connected', { exact: true })).toBeVisible()
        await expect(page.getByText('joined as')).toHaveText('joined as laptop')
        // The row opened when it was switched on: the worker's local functions, all public ones checked.
        await expect(page.getByRole('list', { name: 'shell public functions', exact: true }).locator('code')).toHaveText(['shell::exec', 'shell::spawn'])
        await expect(allPublic('shell')).toBeChecked()
        await rowSummary('state').click()
        await expect(fnBox(longLocal.function_id)).toBeVisible()
        await fnBox(longLocal.function_id).evaluate((el) => el.scrollIntoView({ block: 'center' }))
        await capture('client-picker')
        await expect(page.getByText('1 shared · the hub and the other machines call them by the same id in namespace laptop', { exact: true })).toBeVisible()
        // A function picked from its worker's row joins as its id, warned as that worker; unchecked before a save, nothing is left to save.
        await rowSummary('ide').click()
        await fnBox('coder::read-file').click()
        await expect(stateBadge('ide', 'not saved yet')).toBeVisible()
        await expect(page.getByText('ide, shell can run commands on this machine', { exact: true })).toBeVisible()
        await fnBox('coder::read-file').click()
        await expect(shareSwitch('ide')).not.toBeChecked()
        await expect(saveBar).toHaveCount(0)
        // What the mesh shares with this machine, hub first, each owner behind a count as a namespace, described from the
        // local listing in that namespace: the hub's shell::exec is not this project's.
        await expect(remoteList.locator('summary')).toHaveText(['hub2 functions', 'gpu-box2 functions'])
        await remoteList.locator('summary').first().click()
        await expect(remoteList.getByText('In namespace hub', { exact: true })).toBeVisible()
        await expect(remoteList.getByRole('list', { name: 'hub functions', exact: true }).getByRole('listitem')).toHaveText(['shell::exec Runs the hub\'s command', 'shell::spawn'])
        await remoteList.locator('summary').nth(1).click()
        await expect(remoteList.getByText('In namespace gpu-box', { exact: true })).toBeVisible()
        await expect(remoteList.getByRole('list', { name: 'gpu-box functions', exact: true }).getByRole('listitem')).toHaveText(['image_resize::resize Resizes an image', 'image_resize::thumbnail'])
        // An owner named like a namespace in use here is not mirrored, and says so.
        await expect(remoteList.getByText('Not available here: namespace busy is already in use on this engine', { exact: true })).toBeVisible()
        assert(!/hub::|peer::/.test(await page.evaluate(() => document.body.textContent)), 'no mesh prefix on the client page')
        await capture('client-connected')
        // The list follows what the worker pushes.
        clientRemote = []
        pushStatus()
        await expect(remoteList.getByText('Nothing is shared with this machine yet', { exact: true })).toBeVisible()
        clientRemote = meshRemote
        pushStatus()
        await expect(remoteList.locator('summary')).toHaveCount(2)
        // Leave hub asks first; a cancel calls nothing.
        const connection = page.getByRole('region', { name: 'Hub connection' })
        await button('Leave hub').click()
        await expect(dialog.getByRole('heading', { name: 'Leave the hub?', exact: true })).toBeVisible()
        await expect(dialog).toContainText('joins again only with a different join code or token')
        await expect(dialog).toContainText('loses access to everything shared')
        await capture('leave-confirm')
        await inDialog('Cancel').click()
        await expect(dialog).toHaveCount(0)
        assert(!calls.some((call) => call.id === 'mesh::leave'), 'a cancelled leave calls nothing')
        // A failed leave stays in the dialog; the retry leaves, and a hub that was not told is named.
        mode = 'leave-error'
        await button('Leave hub').click()
        await inDialog('Leave hub').click()
        await expect(dialog.getByRole('alert')).toContainText('not joined to a hub')
        mode = 'populated'
        hold = new Set(['mesh::leave'])
        await inDialog('Retry leave hub').click()
        await expect(inDialog('Leaving…')).toBeDisabled()
        hold = new Set()
        release()
        await expect(dialog).toHaveCount(0)
        await expect(connection.getByText('left hub', { exact: true })).toBeVisible()
        await expect(page.getByText('This engine left the hub', { exact: true })).toBeVisible()
        await expect(connection.getByText(leaveWarning, { exact: true })).toBeVisible()
        await expect(page.getByText(`Left the hub. ${leaveWarning}`, { exact: true })).toBeAttached()
        await expect(button('Leave hub')).toHaveCount(0)
        await expect(page.getByText('joined as')).toHaveCount(0)
        await expect(remoteList.getByText('Shown once this machine is connected', { exact: true })).toBeVisible()
        await capture('client-left')
        // The warning comes from the worker, so a re-read keeps it.
        await button('Refresh').click()
        await expect(connection.getByText(leaveWarning, { exact: true })).toBeVisible()
        await idle('a client that is not connected')

        // A join, as the worker pushes it: every step says what is happening, with no click and no timer.
        const panel = (headline) => connection.getByText(headline, { exact: true })
        const step = async (state, extra, headline, ...texts) => {
          clientState = state
          clientExtra = extra
          before = statusCalls()
          pushStatus()
          // The pushed status makes the page read mesh::status again, with no click.
          await expect.poll(statusCalls).toBeGreaterThan(before)
          await expect(panel(headline)).toBeVisible()
          if (state) await expect(connection.getByText(state, { exact: true })).toBeVisible()
          for (const text of texts) await expect(connection.getByText(text, { exact: false }).first()).toBeVisible()
        }
        await step('starting', {}, 'Starting…', 'The mesh worker is reading its settings.')
        await step('waiting for join', {}, 'Not joined yet', 'The worker joins as soon as they are stored.')
        await step('waiting for join', { error: 'resolve secret://MESH_JOIN: iii: invocation failed: function_not_found: secrets::resolve', retrying: true }, 'Not joined yet',
          'resolve secret://MESH_JOIN: iii: invocation failed: function_not_found: secrets::resolve', 'The worker keeps trying by itself.')
        await expect(connection.getByText('The worker joins as soon as they are stored.')).toHaveCount(0)
        await step('joining', {}, 'Joining the hub…', 'The worker is sending the join code to the hub.')
        await step('waiting for hub', {}, 'Waiting for the hub to accept this machine…', 'This takes up to a minute. Nothing to do.')
        await capture('client-waiting-for-hub')
        await step('error', { error: 'start mesh: hub did not accept the registration within 1m', retrying: true }, 'Not sharing',
          'start mesh: hub did not accept the registration within 1m', 'The worker keeps trying by itself.')
        await capture('client-error')
        await step('join failed', { error: 'hub refused the registration: invalid join code (change client.join to retry)' }, 'The hub refused the join',
          'hub refused the registration: invalid join code (change client.join to retry)', 'Store another join code or token. This one is not tried again.')
        await capture('client-join-failed')
        await step('connecting', {}, 'Connecting to the hub…', 'The worker is waiting for its name and gateway.')
        // Each step is announced to a screen reader.
        await expect(page.locator('.mesh-ui-progress')).toHaveAttribute('aria-live', 'polite')
        clientState = 'connected'
        clientExtra = {}
        pushStatus()
        await expect(connection.getByText('connected', { exact: true })).toBeVisible()
        await expect(page.locator('.mesh-ui-progress')).toBeEmpty()
        await expect(page.getByText('This engine left the hub')).toHaveCount(0)
        await idle('a connected client')
        clientExtra = { hub_wants_version: '0.2.0' }
        pushStatus()
        await expect(page.getByText('Nothing is shared or available until this project\'s mesh worker runs the hub\'s version.', { exact: true })).toBeVisible()
        clientExtra = {}
        pushStatus()
        await expect(page.getByText(/The hub wants version/)).toHaveCount(0)

        // A share is "not saved yet" only while the form is dirty; saved, it is being applied until the worker says otherwise.
        const stateSwitch = page.getByRole('switch', { name: 'Share state', exact: true })
        await expect(shareRow('shell').getByText('shared', { exact: true })).toBeVisible()
        await stateSwitch.click()
        await expect(shareRow('state').getByText('not saved yet', { exact: true })).toBeVisible()
        appliedShare = ['shell']
        stored = await savePage({ ...stored, client: { ...stored.client, share: ['shell', 'state'] } })
        await expect(shareRow('state').getByText('applying…', { exact: true })).toBeVisible()
        await expect(page.getByText('not saved yet')).toHaveCount(0)
        await capture('client-share-applying')
        appliedShare = null
        pushStatus()
        await expect(shareRow('state').getByText('shared', { exact: true })).toBeVisible()
        // Switched off: still shared until the save, then stopping until the worker dropped it.
        await stateSwitch.click()
        await expect(shareRow('state').getByText('shared until you save', { exact: true })).toBeVisible()
        appliedShare = ['shell', 'state']
        stored = await savePage({ ...stored, client: { ...stored.client, share: ['shell'] } })
        await expect(shareRow('state').getByText('stopping…', { exact: true })).toBeVisible()
        appliedShare = null
        pushStatus()
        await expect(rowSummary('state').locator('[data-badge-variant]')).toHaveCount(0)

        // Peer to peer: the switch saves client.peer_to_peer, waits for the worker's status, and the risk text follows it.
        const p2pSwitch = page.getByRole('switch', { name: 'Peer to peer', exact: true })
        const p2pRisk = /do not see, limit or log those calls|the hub does not see, limit or log those calls/
        await expect(p2pSwitch).not.toBeChecked()
        await expect(page.getByText(p2pRisk)).toHaveCount(0)
        await p2pSwitch.click()
        await expect(page.getByText(p2pRisk).first()).toBeVisible()
        await expect(page.getByText('applying…', { exact: true })).toHaveCount(0)
        stored = await savePage({ ...stored, client: { ...stored.client, peer_to_peer: true } })
        assert(calls.some((call) => JSON.stringify(call.data).includes('"peer_to_peer":true')), 'the switch saves client.peer_to_peer')
        await expect(connection.getByText('applying…', { exact: true })).toBeVisible()
        // A hub that wants another version keeps the path off, and its own warning says so.
        clientExtra = { hub_wants_version: '0.2.0' }
        pushStatus()
        await expect(page.getByText(/The hub wants version/)).toBeVisible()
        await expect(connection.getByText('applying…', { exact: true })).toHaveCount(0)
        clientExtra = { peer_to_peer: true }
        pushStatus()
        await expect(connection.getByText('applying…', { exact: true })).toHaveCount(0)
        await expect(page.getByText(p2pRisk).first()).toBeVisible()
        // Each machine says how its calls travel; the hub says nothing.
        clientRemote = [{ machine: 'hub', functions: ['shell::exec'] },
          { machine: 'a', functions: ['x::y'], path: 'hub' }, { machine: 'b', functions: ['x::y'], path: 'direct' },
          { machine: 'c', functions: ['x::y'], path: 'relay' }, { machine: 'd', functions: ['x::y'], path: 'idle' }]
        pushStatus()
        await expect(remoteList.locator('summary')).toHaveText(['hub1 function', 'athrough the hub · 1 function', 'bpeer to peer · direct · 1 function',
          'cpeer to peer · relayed by the hub machine · 1 function', 'dpeer to peer · 1 function'])
        clientRemote = meshRemote
        // Off: stopping until the worker closes the path, and the warning leaves with the switch.
        await p2pSwitch.click()
        await expect(page.getByText(p2pRisk)).toHaveCount(0)
        stored = await savePage({ ...stored, client: { ...stored.client, peer_to_peer: false } })
        await expect(connection.getByText('stopping…', { exact: true })).toBeVisible()
        clientExtra = {}
        pushStatus()
        await expect(connection.getByText('stopping…', { exact: true })).toHaveCount(0)
        await expect(remoteList.locator('summary')).toHaveText(['hub2 functions', 'gpu-box2 functions'])

        // A new machine name renames the joined machine, with no restart.
        hubName = 'laptop'
        requestedName = 'laptop'
        await textbox('Machine name').fill('work')
        await expect(saveBar).toContainText('Unsaved changes · applied within a few seconds')
        stored = await savePage({ ...stored, client: { ...stored.client, name: 'work' } })
        await expect(page.getByText(/Restart the mesh worker/)).toHaveCount(0)
        // Read before the worker handled the save: the rename is on its way, the old name still works.
        await expect(panel('Renaming this machine…')).toBeVisible()
        await expect(page.getByText('joined as')).toContainText('laptop')
        clientState = 'renaming'
        pushStatus()
        await expect(connection.getByText('renaming', { exact: true })).toBeVisible()
        await expect(panel('Renaming this machine…')).toBeVisible()
        await capture('client-renaming')
        // The hub gave another name than the one asked for: the page shows the one the machine has.
        clientState = 'connected'
        hubName = 'work-2'
        requestedName = null
        pushStatus()
        await expect(page.getByText('joined as')).toContainText('work-2')
        await expect(connection.getByText('The hub named this machine work-2: work is taken or reserved there.', { exact: true })).toBeVisible()
        await expect(panel('Renaming this machine…')).toHaveCount(0)
        // The shared function ids follow the name.
        await expect(page.getByText('1 shared · the hub and the other machines call them by the same id in namespace work-2', { exact: true })).toBeVisible()
        await capture('client-renamed')
        // A refused rename keeps the old name and says why.
        await textbox('Machine name').fill('desk')
        requestedName = 'work'
        clientExtra = { rename_error: 'the hub cannot rename machines; update the hub\'s mesh worker' }
        stored = await savePage({ ...stored, client: { ...stored.client, name: 'desk' } })
        await expect(connection.getByText('Could not rename this machine to desk', { exact: true })).toBeVisible()
        await expect(connection.getByText('the hub cannot rename machines; update the hub\'s mesh worker', { exact: true })).toBeVisible()
        await expect(connection.getByText('It keeps the name work-2.')).toBeVisible()
        await expect(connection.getByText('connected', { exact: true })).toBeVisible()
        await expect(panel('Renaming this machine…')).toHaveCount(0)
        await capture('client-rename-refused')
        // Set back to the name the hub answered for: the worker keeps the old refusal, the page does not show it.
        await textbox('Machine name').fill('work')
        stored = await savePage({ ...stored, client: { ...stored.client, name: 'work' } })
        await expect(connection.getByText(/Could not rename/)).toHaveCount(0)
        await expect(panel('Renaming this machine…')).toHaveCount(0)
        // Cleared, the name asks for nothing: a refusal still in the status until the worker reads the save is not shown.
        await textbox('Machine name').fill('')
        stored = await savePage({ ...stored, client: { ...stored.client, name: '' } })
        await expect(connection.getByText(/Could not rename/)).toHaveCount(0)
        await expect(panel('Renaming this machine…')).toHaveCount(0)
        await textbox('Machine name').fill('desk')
        stored = await savePage({ ...stored, client: { ...stored.client, name: 'desk' } })
        await expect(connection.getByText('Could not rename this machine to desk', { exact: true })).toBeVisible()
        // A ${VAR} name is expanded by the worker only: the page names what it can and invents no pending rename.
        const templated = { ...stored, client: { ...stored.client, name: '${MESH_NAME}' } }
        config = structuredClone(templated)
        pushStatus()
        await expect(connection.getByText('Could not rename this machine', { exact: true })).toBeVisible()
        clientExtra = {}
        requestedName = 'desk'
        hubName = 'desk'
        pushStatus()
        await expect(connection.getByText(/Could not rename/)).toHaveCount(0)
        await expect(connection.getByText('connected', { exact: true })).toBeVisible()
        await expect(panel('Renaming this machine…')).toHaveCount(0)
        await expect(connection.getByText(/The hub named this machine/)).toHaveCount(0)
        // A name the hub had to adjust (set outside this page) is called invalid, not taken.
        config = { ...stored, client: { ...stored.client, name: 'desk-' } }
        requestedName = 'desk-'
        pushStatus()
        await expect(connection.getByText('The hub named this machine desk: desk- is not a valid machine name.', { exact: true })).toBeVisible()
        config = structuredClone(stored)
        requestedName = 'work'
        hubName = 'work-2'
        clientExtra = { rename_error: 'the hub cannot rename machines; update the hub\'s mesh worker' }
        pushStatus()
        await expect(connection.getByText('Could not rename this machine to desk', { exact: true })).toBeVisible()
        // The hub gives the name after all (its worker was updated and this one restarted).
        clientExtra = {}
        hubName = null
        requestedName = null
        pushStatus()
        await expect(page.getByText('joined as')).toContainText('desk')
        await expect(connection.getByText(/Could not rename/)).toHaveCount(0)
        await expect(connection.getByText(/The hub named this machine/)).toHaveCount(0)
        // Another hub URL does not move a joined machine, and the page says what does once the worker reports it unused.
        joinedHub = 'https://hub.example.com'
        await textbox('Hub URL').fill('https://other.example.com')
        stored = await savePage({ ...stored, client: { ...stored.client, hub_url: 'https://other.example.com' } })
        clientExtra = { join_unused: true }
        pushStatus()
        await expect(connection.getByText('Joined to https://hub.example.com. Another Hub URL or join code is used only after Leave hub.', { exact: true })).toBeVisible()
        await expect(page.getByText(/Restart the mesh worker/)).toHaveCount(0)
        await capture('client-joined-elsewhere')
        await textbox('Hub URL').fill('https://hub.example.com')
        stored = await savePage({ ...stored, client: { ...stored.client, hub_url: 'https://hub.example.com' } })
        clientExtra = {}
        pushStatus()
        await expect(connection.getByText(/Joined to/)).toHaveCount(0)
        // The same for a registration the hub has not accepted yet, or a new token behind the same reference: only the worker can tell.
        clientState = 'error'
        clientExtra = { error: 'start mesh: hub did not accept the registration within 1m', retrying: true, join_unused: true }
        pushStatus()
        await expect(connection.getByText('Joined to https://hub.example.com. Another Hub URL or join code is used only after Leave hub.', { exact: true })).toBeVisible()
        clientState = 'connected'
        clientExtra = {}
        joinedHub = null
        pushStatus()
        await expect(connection.getByText(/Joined to/)).toHaveCount(0)
        // A machine the hub removed gets the same action, and a hub that was told leaves no warning.
        clientState = 'removed by hub'
        leaveWarning = ''
        await button('Refresh').click()
        await expect(connection.getByText('removed by hub', { exact: true })).toBeVisible()
        await expect(connection.getByText('the hub removed this machine; leave the hub, then join with a new join code', { exact: true })).toBeVisible()
        await capture('client-removed')
        await button('Leave hub').click()
        await expect(dialog).toContainText('The hub already removed this machine')
        await inDialog('Leave hub').click()
        await expect(connection.getByText('left hub', { exact: true })).toBeVisible()
        await expect(page.getByText('Not sharing')).toHaveCount(0)
        await expect(page.getByText('Left the hub. This engine no longer shares workers.', { exact: true })).toBeAttached()
        clientState = 'connected'
        pushStatus()
        await expect(button('Leave hub')).toBeVisible()
        // Only the mode needs a restart: the worker says so when the stored entry is no longer a client.
        config = { ...stored, mode: 'hub' }
        clientState = 'restart required'
        pushStatus()
        await expect(page.getByText('Restart the mesh worker to switch to hub mode', { exact: true })).toBeVisible()
        config = structuredClone(stored)
        clientState = 'connected'
        pushStatus()
        await expect(page.getByText(/Restart the mesh worker/)).toHaveCount(0)
        // The host form keeps the entry it loaded before the page saved; a fresh document reads the stored one.
        await page.goto(`${url}/?client=${randomUUID()}#/worker/mesh/mesh-manager`)
        await button('Settings').click()
        await expect(page).toHaveURL(/#\/configuration\/workers\/mesh-lab$/)
        await expect(page.getByText('Client mode has no advanced settings.', { exact: true })).toBeVisible()
        for (const label of ['Listen address', 'Proxy URL', 'Public URL', 'Hub URL']) await expect(textbox(label)).toHaveCount(0)
        await expect(page.getByText('Advanced networking', { exact: true })).toHaveCount(0)
        assert(calls.some((call) => call.id === 'configuration::get' && call.data.raw === true && call.namespace === 'default'))
        assert(calls.every((call) => !call.id.startsWith('configuration::') || call.namespace === 'default'))
        assert.deepEqual(errors, [])
        console.log(`PASS ${viewport.width}px ${theme}: client fields, machine-name validation, share list with the mesh-wide warning, what the mesh shares listed and pushed with both empty states, leave hub confirmed and offered after a removal, leave warning kept on re-read, every join step pushed and announced, saved shares applying and stopping, rename pending, adjusted and refused, hub URL kept while joined, restart only for the mode${timed ? ', nothing polled' : ''}, client-only form`)
      }
      const openDraft = async (value) => {
        config = structuredClone(value)
        // A fresh document gives each draft its own host baseline/query cache.
        // An unconstrained fixture schema lets the host serialize pre-existing custom shapes.
        activeSchema = {}
        mode = 'populated'
        running = 'hub'
        await page.goto(`${url}/?draft=${randomUUID()}#/worker/mesh/mesh-manager`)
        try {
          await button('Settings').click()
        } catch (error) {
          await writeFile(resolve(artifacts, 'host-open-draft-diagnostic.json'), JSON.stringify({ errors, calls, body: await page.locator('body').innerText() }, null, 2))
          throw error
        }
        await expect(page).toHaveURL(/#\/configuration\/workers\/mesh-lab$/)
      }
      const persist = async (expected) => {
        const count = saved.length
        await button('Save changes').click()
        await expect.poll(() => saved.length).toBe(count + 1)
        await expect(button('Save changes')).toHaveCount(0)
        assert.deepEqual(saved.at(-1).value, expected, 'host receives the entire preserved draft')
      }
      const replace = (label) => button(`Replace ${label} raw value with a literal value`)
      const unchanged = async () => {
        await expect(button('Save changes')).toHaveCount(0)
      }
      // public_url moved to the page; the form's unrelated edit is now the Proxy URL.
      const otherProxy = 'ws://127.0.0.1:49201'
      if (!opaqueOnly) {
        const focusDraft = { ...initialConfig, trusted_proxies: ['127.0.0.1/32'] }
        for (const field of ['trusted_proxies.0']) {
          await openDraft(focusDraft)
          const target = page.locator(`[data-field="${field}"]`)
          await expect(target).toHaveCount(1)
          const disclosure = target.locator('xpath=ancestor::details[1]')
          await expect(disclosure).not.toHaveAttribute('open', '')
          await expect(target).toBeHidden()
          await page.evaluate((field) => { window.location.hash = `/configuration/workers/mesh-lab/${field.split('.').join('/')}` }, field)
          await expect(target).toBeVisible()
          await expect(target).toBeFocused()
          await expect(disclosure).toHaveAttribute('open', '')
          await unchanged()
          await capture(`focus-${field}`)
        }
        console.log(`PASS ${viewport.width}px ${theme}: deep links reveal and focus closed advanced settings`)
      }
      if (focusOnly) {
        await context.close()
        continue
      }
      if (!opaqueCase || opaqueCase === 'root') {
        await openDraft('${MESH_CONFIG}')
        await expect(textbox('Listen address')).toHaveCount(0)
        const rawRoot = textbox('Mesh configuration')
        await expect(rawRoot).toHaveValue('${MESH_CONFIG}')
        await unchanged()
        await capture('opaque-root')
        await rawRoot.fill('${OTHER_MESH_CONFIG}')
        await persist('${OTHER_MESH_CONFIG}')
        await openDraft('${MESH_CONFIG}')
        await replace('Mesh configuration').click()
        await textbox('Proxy URL').fill(otherProxy)
        await persist({ ...defaults, proxy_url: otherProxy })
        console.log(`PASS ${viewport.width}px ${theme}: opaque root remains raw until explicit conversion; complete raw/default drafts round-trip through host`)
      }
      if (!opaqueCase && viewport.width === 1440 && theme === 'light') {
        for (const value of [null, false, 42, ['${ROOT_ITEM}']]) {
          await openDraft(value)
          const raw = textbox('Mesh configuration')
          await expect(raw).toHaveValue(JSON.stringify(value))
          await expect(raw).toHaveJSProperty('readOnly', true)
          await expect(textbox('Listen address')).toHaveCount(0)
          await unchanged()
          if (value === 42) await capture('custom-root')
          await replace('Mesh configuration').click()
          await persist(defaults)
        }
        // The Public URL boundary left with the field: the form no longer renders public_url.
        const boundaries = [
          { name: 'Trusted proxies', advanced: true, patch: { trusted_proxies: null }, after: { trusted_proxies: [] } },
          { name: 'Proxy URL', patch: { proxy_url: { custom: '${PROXY}' } }, after: { proxy_url: '' } },
          { name: 'Gateway port', patch: { gateway_port: '${GATEWAY_PORT}' }, after: { gateway_port: 49135 } },
        ]
        for (const boundary of boundaries) {
          const draft = { ...initialConfig, ...boundary.patch, unrelated: '${KEEP_THIS}' }
          await openDraft(draft)
          if (boundary.advanced) await page.getByText('Advanced networking', { exact: true }).click()
          const raw = textbox(boundary.name)
          await expect(raw).toBeVisible()
          await unchanged()
          if (boundary.name !== 'Proxy URL') {
            await textbox('Proxy URL').fill(otherProxy)
            await persist({ ...draft, proxy_url: otherProxy })
            await openDraft(draft)
            if (boundary.advanced) await page.getByText('Advanced networking', { exact: true }).click()
          }
          await replace(boundary.name).click()
          await persist({ ...draft, ...boundary.after })
        }
        const absent = { public_url: '', listen: '${KEEP_LISTENER}' }
        await openDraft(absent)
        await unchanged()
        await textbox('Proxy URL').fill(otherProxy)
        await persist({ ...absent, proxy_url: otherProxy })
        console.log('PASS opaque shape matrix: 4 custom roots, 3 nested boundaries, absent optional parents, explicit conversion and complete sibling/template preservation')
      }
      if (timed && !opaqueOnly && !focusOnly) {
        // A hub that never applies the saved tunnel: after its deadline the page says so, having read nothing meanwhile.
        // Last in this context, because the fake clock stays installed in it.
        config = { ...initialConfig, tunnel: { enabled: true } }
        applied = initialConfig
        await page.clock.install()
        await page.goto(`${url}/?stall=${randomUUID()}#/worker/mesh/mesh-manager`)
        await expect(reach('Public tunnel')).toHaveAttribute('aria-pressed', 'true')
        const stalled = page.getByText('The hub has not reported a tunnel result. Check the mesh and tunnel workers, then refresh.', { exact: true })
        await expect(stalled).toHaveCount(0)
        const before = statusCalls()
        await page.clock.fastForward(13 * 60_000)
        await expect(stalled).toBeVisible()
        await delay(1000)
        assert.equal(statusCalls(), before, 'the deadline reads nothing')
        // An install Compose accepted, but tunnel never starts: the step says so after its own deadline.
        tunnelWorkerConfig = null
        await button('Refresh').click()
        await workerStep.getByRole('button', { name: 'Install tunnel', exact: true }).click()
        await inDialog('Install tunnel').click()
        await expect(workerStep.getByText('Installing… this list updates when tunnel starts.', { exact: true })).toBeVisible()
        await delay(1000)
        const quiet = statusCalls()
        await page.clock.fastForward(13 * 60_000)
        await expect(workerStep.getByText('tunnel has not started yet. Check its install in Compose, or install it again.', { exact: true })).toBeVisible()
        await delay(1000)
        assert.equal(statusCalls(), quiet, 'the install deadline reads nothing')
        // Not a dead end: installing again starts a new operation with a full deadline of its own.
        await workerStep.getByRole('button', { name: 'Install tunnel', exact: true }).click()
        await inDialog('Install tunnel').click()
        await expect(workerStep.getByText('Installing… this list updates when tunnel starts.', { exact: true })).toBeVisible()
        const retried = calls.filter((call) => call.id === 'compose::add').slice(-2)
        assert.notEqual(retried[0].data.operation_id, retried[1].data.operation_id, 'each install is its own operation')
        applied = null
        console.log(`PASS ${viewport.width}px ${theme}: a hub that goes quiet and an install that never starts are named after their deadline, with no polling, and the install is offered again`)
      }
      assert.deepEqual(errors, [], 'opaque drafts render without host/loader errors')
      await context.close()
    }
  }
  await writeFile(resolve(artifacts, 'captures.json'), JSON.stringify(results, null, 2))
} finally {
  await browser?.close()
  vite.kill('SIGTERM')
  await writeFile(resolve(artifacts, 'vite.log'), viteLog)
}
