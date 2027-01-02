// A stand-in for expo-device-hub 0.26.1, as far as this worker asks it: its
// routes and answers are those of dist/server and vendor. `on/` holds what runs.
import crypto from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'

const there = process.env.MACHINE
const file = (name) => path.join(there, name)
const told = (name) => fs.existsSync(file(name)) && fs.readFileSync(file(name), 'utf8')
const log = (line) => fs.appendFileSync(file('hub-log'), `${line}\n`)
const token = `tok-${crypto.randomBytes(8).toString('hex')}`
const port = Number(process.argv[process.argv.indexOf('--port') + 1])
const OFF = 'AAAAAAAA-0000-4000-8000-000000000001'
const ON = 'BBBBBBBB-0000-4000-8000-000000000002'
const SERIAL = 'emulator-5554'
fs.writeFileSync(file(`pids/${process.pid}`), 'hub')

const runs = (id) => fs.existsSync(file(`on/${id}`))
const start = (id) => fs.writeFileSync(file(`on/${id}`), '')
const stop = (id) => fs.rmSync(file(`on/${id}`), { force: true })
const sim = (id, name) => ({ id, name, version: 'iOS 27.0', platform: 'ios', booted: runs(id), physical: false })

function list() {
  const emulator = { name: 'Pixel_8', version: 'Android 16.0', platform: 'android', physical: false }
  const phone = { id: 'R5CT', name: 'samsung S24', version: 'Android 15.0', platform: 'android', booted: true }
  return {
    simulators: told('no-simctl') ? [] : [sim(OFF, 'iPhone 17 Pro'), sim(ON, 'iPhone 17 Pro')],
    // One that never ran is left out, as the real one does.
    emulators: [{ ...phone, physical: true }, ...(runs('Pixel_8') ? [{ ...emulator, id: SERIAL, booted: true }] : [])],
    errors: told('no-simctl') ? [{ message: '[apple-utils] Failed to list devices:', error: token }] : [],
  }
}

async function boot({ platform, id, name }) {
  // What was noted by then.
  const notes = fs.readdirSync(file('notes')).filter((n) => n.endsWith('.json'))
  fs.writeFileSync(file('noted'), notes.map((n) => fs.readFileSync(file(`notes/${n}`))).join(''))
  if (told('boot-hangs')) await new Promise(() => {})
  await new Promise((done) => setTimeout(done, 100))
  if (told('boot-fails')) {
    start('Pixel_8')
    const error = `Error: timed out /Users/somebody ${token}`
    return { ok: false, id: SERIAL, serial: SERIAL, error: 'Failed while waiting', errors: [{ message: 'x', error }] }
  }
  if (platform === 'ios') {
    start(id)
    return { ok: true, id, errors: [] }
  }
  start(name)
  return { ok: true, id: SERIAL, serial: SERIAL, errors: [] }
}

const frame = (tag, body) => {
  const out = Buffer.alloc(5 + body.length)
  out.writeUInt32BE(body.length + 1)
  out[4] = tag
  Buffer.from(body).copy(out, 5)
  return out
}
// The beginning of a PNG, which tells the size of a screen.
const png = (width, height) => {
  const out = Buffer.alloc(33)
  Buffer.from('89504e470d0a1a0a0000000d49484452', 'hex').copy(out)
  out.writeUInt32BE(width, 16)
  out.writeUInt32BE(height, 20)
  Buffer.from('0802000000', 'hex').copy(out, 24)
  out.writeUInt32BE(crc(out.subarray(12, 29)), 29)
  // Where its pixels would begin.
  return Buffer.concat([out, Buffer.from('0000000049444154' + '35af061e', 'hex')])
}
const crc = (bytes) => {
  let value = ~0
  for (const byte of bytes) {
    value ^= byte
    for (let i = 0; i < 8; i++) value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0)
  }
  return ~value >>> 0
}

const server = http.createServer(async (request, response) => {
  const url = new URL(request.url, 'http://hub')
  const say = (body, status = 200) => response.writeHead(status).end(JSON.stringify(body))
  if (url.pathname === '/readyz') return response.end('ok')
  if (request.headers.authorization !== `Bearer ${token}`) {
    log(`refused ${url.pathname}`)
    return say({ ok: false }, 401)
  }
  let text = ''
  for await (const chunk of request) text += chunk
  const body = text ? JSON.parse(text) : {}
  log(`${request.method} ${request.url} ${text}`.trim())
  if (told('broken')) return say({ ok: false, error: `/Users/somebody ${token}` }, 500)
  const device = url.searchParams.get('device')
  switch (url.pathname) {
    case '/api/devices':
      return say(list())
    case '/api/devices/boot':
      return say(await boot(body))
    case '/api/devices/shutdown':
      stop('Pixel_8')
      return say({ ok: body.id === SERIAL })
    case '/vendor/serve-sim/grid/api/start':
      return say({ ok: true })
    case '/vendor/serve-sim/grid/api/shutdown':
      stop(body.udid)
      return say({ ok: true })
    case '/vendor/serve-sim/api/screenshot':
      return device === ON ? say({ ok: false }, 500) : response.end(png(1206, 2622))
    case '/vendor/serve-emu/api/screenshot':
      return response.end(png(1080, 2400))
    case '/vendor/serve-emu/health':
      return say({ ok: true, status: 'streaming', size: { width: 540, height: 1200 } })
  }
  const helper = /^\/vendor\/serve-sim\/helper\/([\w-]+)\/([\w.]+)$/.exec(url.pathname)
  if (helper?.[2] === 'config') return say({ width: 1206, height: 2622, orientation: 'portrait' })
  if (helper?.[2] === 'stream.mjpeg') return response.write('--frame\r\n')
  if (helper?.[2] === 'stream.avcc') {
    response.write(frame(4, 'jpeg'))
    // Cut in the middle, as a network does.
    const rest = Buffer.concat([frame(1, 'sets'), frame(2, 'picture')])
    response.write(rest.subarray(0, 7))
    return setTimeout(() => response.write(rest.subarray(7)), 50)
  }
  say({ ok: false }, 404)
})

const message = (kind, body) => {
  const head = body.length < 126 ? Buffer.from([0x80 | kind, body.length]) : Buffer.from([0x80 | kind, 126, 0, 0])
  if (body.length >= 126) head.writeUInt16BE(body.length, 2)
  return Buffer.concat([head, body])
}
function semu(isKey, ...units) {
  const head = Buffer.alloc(16)
  head.write('SEMU')
  head[4] = 1
  head[5] = isKey ? 1 : 0
  return message(2, Buffer.concat([head, ...units.map((unit) => Buffer.from([0, 0, 0, 1, ...unit]))]))
}

server.on('upgrade', (request, socket) => {
  if (request.headers.authorization !== `Bearer ${token}`) return socket.destroy()
  const accept = crypto.createHash('sha1').update(`${request.headers['sec-websocket-key']}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
  socket.on('error', () => {})
  socket.write(
    `HTTP/1.1 101 x\r\nupgrade: websocket\r\nconnection: upgrade\r\nsec-websocket-accept: ${accept.digest('base64')}\r\n\r\n`,
  )
  const url = new URL(request.url, 'http://hub')
  if (url.pathname.endsWith('/helper/ws')) {
    socket.write(message(2, Buffer.from([0x83])))
    const screen = { width: 1206, height: 2622, orientation: 'portrait', inputUnavailable: false }
    socket.write(message(2, Buffer.from(`\x82${JSON.stringify(screen)}`, 'latin1')))
  } else if (url.searchParams.get('frame-meta') === '1') {
    socket.write(semu(true, [0x67, 0x42, 0xc0, 0x1f], [0x68, 0xce], [0x65, 7]))
    socket.write(semu(false, [0x41, 8]))
  }
  let held = Buffer.alloc(0)
  socket.on('data', (piece) => {
    held = Buffer.concat([held, piece])
    while (held.length >= 6) {
      let length = held[1] & 0x7f
      const at = length === 126 ? 4 : 2
      if (length === 126) length = held.readUInt16BE(2)
      if (held.length < at + 4 + length) return
      const mask = held.subarray(at, at + 4)
      const body = held.subarray(at + 4, at + 4 + length).map((byte, i) => byte ^ mask[i % 4])
      if ((held[0] & 0xf) < 3) log(`heard ${Buffer.from(body).toString('latin1')}`)
      held = held.subarray(at + 4 + length)
    }
  })
})

const ignores = told('stubborn')
process.on('SIGTERM', () => ignores || process.exit(0))
server.listen(port, '127.0.0.1', () => console.log(`  Local:   http://localhost:${port}/?token=${token}`))
