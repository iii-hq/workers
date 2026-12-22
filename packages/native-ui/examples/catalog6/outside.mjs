/**
 * The world outside a sealed page: an address that answers whatever comes,
 * so that a way out of sealed.html works, and says who came.
 *
 *   node examples/catalog6/outside.mjs [host] [port]
 *
 * prints the address, then a line per visit. A test in JavaScript takes
 * `serveOutside` and `sealedFor`. A browser finds no peer on the loopback:
 * for the peer connections give the machine's own address as `host`.
 */
import { createHash } from 'node:crypto'
import { createSocket } from 'node:dgram'
import { createServer } from 'node:http'
import { fileURLToPath } from 'node:url'
import { files, sealed } from './fixtures.mjs'

/** sealed.html with every way out leading to `address`. */
export const sealedFor = (address) => files[sealed.path].bytes.toString().replaceAll(sealed.placeholder, address)

const GIF = Buffer.from('R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==', 'base64')
/** A tenth of a second of silence. */
const WAV = Buffer.alloc(44 + 1600)
WAV.write('RIFF', 0)
WAV.writeUInt32LE(36 + 1600, 4)
WAV.write('WAVEfmt ', 8)
WAV.writeUInt32LE(16, 16)
WAV.writeUInt16LE(1, 20)
WAV.writeUInt16LE(1, 22)
WAV.writeUInt32LE(8000, 24)
WAV.writeUInt32LE(16000, 28)
WAV.writeUInt16LE(2, 32)
WAV.writeUInt16LE(16, 34)
WAV.write('data', 36)
WAV.writeUInt32LE(1600, 40)
const BODIES = {
  gif: ['image/gif', GIF],
  js: ['text/javascript', 'self.reached = true'],
  css: ['text/css', 'body { color: red }'],
  wav: ['audio/wav', WAV],
}

/** The answer to a STUN binding request (RFC 5389): the address it came from, with which a peer connection has got out. */
function bound(request, { address, port }) {
  const answer = Buffer.alloc(32)
  answer.writeUInt16BE(0x0101, 0)
  answer.writeUInt16BE(12, 2)
  request.copy(answer, 4, 4, 20)
  answer.writeUInt16BE(0x0020, 20)
  answer.writeUInt16BE(8, 22)
  answer.writeUInt8(1, 25)
  answer.writeUInt16BE(port ^ 0x2112, 26)
  address.split('.').forEach((part, i) => {
    answer.writeUInt8(Number(part) ^ answer[4 + i], 28 + i)
  })
  return answer
}

/** Opens `http` and a UDP socket on the same port. A port free for the one may be taken for the other: with 0, another is tried. */
async function bothOn(http, host, port, tries = 20) {
  await new Promise((done, failed) => http.once('error', failed).listen(port, host, done))
  const bind = http.address().port
  const stun = createSocket('udp4')
  try {
    await new Promise((done, failed) => stun.once('error', failed).bind(bind, host, done))
    return { stun, bind }
  } catch (err) {
    stun.close()
    await new Promise((done) => http.close(done))
    if (port !== 0 || tries === 1) throw err
    return bothOn(http, host, port, tries - 1)
  }
}

/**
 * Serves HTTP, WebSocket and STUN on one port. `came` has every visit in
 * order: `connection` for one that opens, then `GET /fetch`, `stun`.
 */
export async function serveOutside({ host = '127.0.0.1', port = 0, visit = () => {} } = {}) {
  const came = []
  const see = (what) => {
    came.push(what)
    visit(what)
  }
  const http = createServer((request, response) => {
    see(`${request.method} ${request.url}`)
    const [type, body] = BODIES[request.url.split('.').pop()] ?? ['text/html', '<h1>Outside</h1>']
    response.writeHead(200, { 'content-type': type, 'access-control-allow-origin': '*', 'cache-control': 'no-store' })
    response.end(body)
  })
  const open = new Set()
  http.on('connection', (socket) => {
    see('connection')
    open.add(socket)
    socket.on('close', () => open.delete(socket))
  })
  http.on('upgrade', (request, socket) => {
    see(`${request.method} ${request.url}`)
    const key = `${request.headers['sec-websocket-key']}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`
    const accept = createHash('sha1').update(key).digest('base64')
    socket.write(
      `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
    )
  })
  const { stun, bind } = await bothOn(http, host, port)
  stun.on('message', (request, from) => {
    see('stun')
    if (request.length >= 20 && request.readUInt16BE(0) === 1) stun.send(bound(request, from), from.port, from.address)
  })
  const close = async () => {
    for (const socket of open) socket.destroy()
    await Promise.all([new Promise((done) => http.close(done)), new Promise((done) => stun.close(done))])
  }
  return { address: `http://${host}:${bind}/`, came, close }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [host, port] = process.argv.slice(2)
  const { address } = await serveOutside({ host, port: Number(port ?? 0), visit: (what) => console.log(what) })
  console.log(address)
}
