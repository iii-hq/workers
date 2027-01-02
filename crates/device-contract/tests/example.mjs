import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { randomInt } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { join } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { chromium } from '@playwright/test'
import Ajv from 'ajv'

const root = fileURLToPath(new URL('../', import.meta.url))
const sdk = 'https://cdn.jsdelivr.net/npm/iii-browser-sdk@0.28.2/dist/'
const ajv = new Ajv({ strict: false, validateFormats: false })
const ids = ['camera::list', 'camera::capture', 'location::current', 'notification::show']
const read = path => readFile(join(root, path), 'utf8')
const schemas = new Map()
async function schema(id) {
  if (!schemas.has(id)) schemas.set(id, JSON.parse(await read('schemas/' + id.replace('::', '.') + '.json')))
  return schemas.get(id)
}

async function listen(server) {
  for (let i = 0; i < 20; i++) {
    try {
      server.listen(randomInt(10000, 32768), '127.0.0.1')
      await once(server, 'listening')
      return server.address().port
    } catch (error) {
      if (error.code !== 'EADDRINUSE') throw error
    }
  }
  throw new Error('No free port')
}

// Check the examples in the same language as a page reading the schemas.
const cases = JSON.parse(await read('fixtures/cases.json'), (_, v) =>
  v?.repeat && Number.isInteger(v.times) ? v.repeat.repeat(v.times) : v)
for (const { function_id, name, request, result } of cases.requests) {
  const { request_schema } = await schema(function_id)
  assert.equal(ajv.validate(request_schema, request), result !== 'invalid', name + ': ' + ajv.errorsText())
}
for (const { function_id, name, response, valid } of cases.responses) {
  const { response_schema } = await schema(function_id)
  assert.equal(ajv.validate(response_schema, response), valid, name + ': ' + ajv.errorsText())
}
for (const { function_id, name, read, valid } of cases.read_errors) {
  const { error_codes, read_error_schemas } = await schema(function_id)
  assert.ok(error_codes.includes(read.code))
  const shape = read_error_schemas?.[read.code]
  if (shape) assert.equal(ajv.validate(shape, read), valid, name)
}
for (const { function_id, name, wire, read } of cases.wire_errors) {
  const { wire_error_schema, read_error_schemas } = await schema(function_id)
  assert.ok(ajv.validate(wire_error_schema, wire), name)
  const shape = read_error_schemas?.[read?.code]
  if (shape) assert.ok(ajv.validate(shape, read), name)
}

// Chromium supplies one camera. Give it a second name, a failed camera and
// a stream of black frames to exercise the order and the shutter.
async function checkCameraOrder(page, call, unavailable) {
  await page.evaluate(() => {
    const media = navigator.mediaDevices
    const get = media.getUserMedia.bind(media)
    window.attempts = []
    media.enumerateDevices = async () => ['desk', 'side', 'failed', 'covered'].map(deviceId => ({
      kind: 'videoinput', deviceId, label: deviceId,
    }))
    media.getUserMedia = async ({ video }) => {
      const id = video.deviceId?.exact ?? video.facingMode?.exact
      window.attempts.push(id)
      if (video.facingMode) throw new DOMException('No match', 'OverconstrainedError')
      if (id === 'failed') throw new DOMException('Camera busy', 'NotReadableError')
      if (id === 'covered') {
        const canvas = document.createElement('canvas')
        canvas.getContext('2d').fillRect(0, 0, canvas.width, canvas.height)
        const stream = canvas.captureStream()
        window.tracks.push(...stream.getTracks())
        return stream
      }
      const stream = await get({ video: true })
      const track = stream.getVideoTracks()[0]
      const settings = track.getSettings()
      track.getSettings = () => ({ ...settings, deviceId: id })
      return stream
    }
  })
  const attempts = () => page.evaluate(() => window.attempts.splice(0))
  for (const [request, order] of [
    [{}, ['desk']],
    [{ camera: ['back', 'desk'] }, ['environment', 'desk']],
    [{ camera: ['missing', 'failed', 'covered', 'side', 'desk'] }, ['failed', 'covered', 'side']],
  ]) {
    const photo = await call('camera::capture', request)
    assert.equal(photo.details.camera_id, order.at(-1))
    assert.deepEqual(await attempts(), order)
  }
  await unavailable({ camera: 'back' })
  assert.deepEqual(await attempts(), ['environment'])
  await unavailable({ camera: 'front' })
  assert.deepEqual(await attempts(), ['user'])
  await unavailable({ camera: 'covered' })
  assert.deepEqual(await attempts(), ['covered'])
  assert.ok(await page.evaluate(() => window.tracks.every(track => track.readyState === 'ended')))
}

async function exercise(browser, address, origin) {
  const page = await browser.newPage({
    geolocation: { latitude: 12, longitude: 34, accuracy: 5 },
    permissions: ['camera', 'geolocation', 'notifications'],
  })
  page.on('pageerror', error => console.error(error))
  page.on('websocket', socket => socket.on('socketerror', message => console.error(message)))
  const dialogs = []
  page.on('dialog', dialog => {
    dialogs.push(dialog.message())
    return dialog.dismiss()
  })
  // Keep the test offline. The page itself comes from a loopback listener
  // so Chromium knows it can reach a local engine.
  await page.route(sdk + '*', route => {
    const file = route.request().url().slice(sdk.length)
    const path = fileURLToPath(new URL(file, import.meta.resolve('iii-browser-sdk')))
    return route.fulfill({ path, contentType: 'text/javascript', headers: { 'access-control-allow-origin': '*' } })
  })
  await page.addInitScript(() => {
    window.tracks = []
    const media = navigator.mediaDevices
    const get = media.getUserMedia.bind(media)
    media.getUserMedia = async options => {
      const stream = await get(options)
      window.tracks.push(...stream.getTracks())
      return stream
    }
  })
  const registrations = []
  page.on('websocket', socket => socket.on('framesent', ({ payload }) => {
    if (typeof payload !== 'string' || !payload.includes('registerfunction')) return
    const frame = JSON.parse(payload)
    if (frame.type === 'registerfunction') registrations.push(frame)
  }))
  await page.goto(origin + '/?engine=' + encodeURIComponent(address))
  await page.waitForFunction(() => document.querySelector('output').textContent.endsWith('· connected'), null, { timeout: 12000 })
  await page.evaluate(async ({ sdk, address }) => {
    const { registerWorker } = await import(sdk + 'index.mjs')
    window.caller = registerWorker(address, { invocationTimeoutMs: 5000 })
  }, { sdk, address })

  async function registered(expected) {
    for (let attempt = 0; ; attempt++) {
      const actual = await page.evaluate(async () => {
        const { functions } = await window.caller.call({ function_id: 'engine::functions::list', payload: {} })
        return functions.filter(row => row.namespace === 'laptop').map(row => row.function_id).sort()
      })
      if (attempt === 30 || actual.join() === expected.toSorted().join()) {
        assert.deepEqual(actual, expected.toSorted())
        return
      }
      await wait(100)
    }
  }
  async function call(function_id, payload = {}) {
    const answer = await page.evaluate(({ function_id, payload }) =>
      window.caller.call({ function_id, namespace: 'laptop', payload }), { function_id, payload })
    assert.ok(ajv.validate((await schema(function_id)).response_schema, answer), ajv.errorsText())
    return answer
  }
  await registered([])
  assert.equal(await page.locator('input:checked').count(), 0)
  for (const code of ['WAITS_FOR_PERSON', 'NOT_ALLOWED_YET', 'retry_after_ms=3000']) {
    assert.ok(await page.getByText(code, { exact: true }).isVisible())
  }
  await page.check('#camera')
  await registered(ids.slice(0, 2))
  const { cameras } = await call('camera::list')
  assert.ok(cameras[0].connected)
  async function refused(function_id, payload, expected) {
    // Playwright loses the message when the SDK rejects with a plain object.
    const refusal = await page.evaluate(({ function_id, payload }) => window.caller.call({
      function_id, namespace: 'laptop', payload,
    }).then(() => null, error => ({ code: error.code, message: error.message })), { function_id, payload })
    assert.equal(refusal?.code, 'invocation_failed')
    assert.equal(refusal.message.match(/^([A-Z_]+): \S/)?.[1], expected)
    assert.ok(ajv.validate((await schema(function_id)).wire_error_schema, refusal))
  }
  const unavailable = payload => refused('camera::capture', payload, 'NOT_AVAILABLE')
  await unavailable({ require_person: true })
  await unavailable({ upload: { url: 'https://photos.example', headers: { 'Content-Type': 'image/jpeg' } } })
  assert.equal(await page.evaluate(() => window.tracks.length), 0)
  const photo = await call('camera::capture', { camera: ['missing', cameras[0].id] })
  assert.equal(photo.details.camera_id, cameras[0].id)
  assert.ok(photo.details.width > 0 && photo.details.height > 0)
  assert.ok(photo.content[0].data.startsWith('/9j/'))
  const dimensions = await page.evaluate(async block => {
    const image = new Image()
    image.src = 'data:image/jpeg;base64,' + block.data
    await image.decode()
    return [image.naturalWidth, image.naturalHeight]
  }, photo.content[0])
  assert.deepEqual(dimensions, [photo.details.width, photo.details.height])
  assert.deepEqual(await page.evaluate(() => window.tracks.map(t => t.readyState)), ['ended'])
  const log = page.getByRole('list', { name: 'Recent uses' }).getByRole('listitem')
  assert.match(await log.first().textContent(), /^Photo taken \d{2}:\d{2}$/)
  await checkCameraOrder(page, call, unavailable)
  assert.equal(await log.count(), 4)
  await page.check('#location')
  await page.check('#notifications')
  await registered(ids)
  assert.deepEqual(registrations.map(r => r.id).sort(), ids.toSorted())
  assert.ok(registrations.every(r => r.observable === false))
  assert.equal((await call('location::current')).latitude, 12)
  assert.match(await log.first().textContent(), /^Location sent \d{2}:\d{2}$/)
  assert.match(await log.nth(1).textContent(), /^Photo taken /)
  for (let i = 0; i < 9; i++) await call('location::current', { max_age_ms: 60000 })
  assert.equal(await log.count(), 10)
  assert.ok((await log.allTextContents()).every(line => line.startsWith('Location sent ')))
  await page.evaluate(() => {
    navigator.geolocation.getCurrentPosition = (_, reject) => reject({ code: 1 })
  })
  await refused('location::current', {}, 'PERMISSION_MISSING')
  assert.deepEqual(dialogs, [])
  const notice = { id: 'test', title: 'Ready', silent: true }
  assert.equal((await call('notification::show', notice)).shown, true)
  await call('notification::show', { ...notice, title: 'Repeat' })
  assert.equal(await page.textContent('article'), 'Ready')
  await page.uncheck('#camera')
  await registered(ids.slice(2))
  await page.uncheck('#location')
  await page.uncheck('#notifications')
  await registered([])
}

const listener = createServer()
const port = await listen(listener)
await new Promise(resolve => listener.close(resolve))
const html = await read('example/index.html')
const js = await read('example/device.js')
const server = createServer((req, res) => {
  if (req.url === '/device.js') res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(js)
  else if (req.url.startsWith('/?')) res.writeHead(200, { 'Content-Type': 'text/html' }).end(html)
  else res.writeHead(404).end()
})
const address = 'ws://127.0.0.1:' + port
process.env.III_ENGINE_WS_URL = process.env.III_URL = address
const home = await mkdtemp(join(root, 'target-device-'))
let browser, engine
try {
  // The engine refuses pages it wasn't told about.
  const origin = 'http://127.0.0.1:' + await listen(server)
  const config = join(home, 'config.yaml')
  await writeFile(config, `workers:
  - name: iii-worker-manager
    config:
      host: 127.0.0.1
      port: ${port}
      allowed_origins: ["${origin}"]
`)
  engine = spawn(process.env.III_ENGINE_BIN || 'iii', ['--no-update-check', '--config', config], {
    cwd: home, env: { ...process.env, HOME: home }, stdio: ['ignore', 'ignore', 'inherit'],
  })
  await once(engine, 'spawn')
  browser = await chromium.launch({
    // The headless shell denies notifications even with permission granted.
    channel: 'chromium',
    executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
    args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'],
  })
  await exercise(browser, address, origin)
  console.log('Schemas, switches, one photo, location and notification passed.')
} finally {
  server.close()
  await browser?.close()
  if (engine?.pid && engine.exitCode === null && engine.signalCode === null) {
    const args = execFileSync('ps', ['-o', 'pid,ppid,args', '-p', String(engine.pid)], { encoding: 'utf8' })
    assert.ok(args.includes(home))
    engine.kill('SIGTERM')
    await once(engine, 'exit')
  }
  await rm(home, { recursive: true, force: true })
}
