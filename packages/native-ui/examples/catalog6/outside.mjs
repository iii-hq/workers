/**
 * The world outside a sealed page: an address that answers whatever comes,
 * so that a way out of sealed.html works, and says who came. A connection
 * counts when it opens, whether a request follows or not, and so does a
 * name that is looked up.
 *
 *   node examples/catalog6/outside.mjs [host] [port] [name server's port]
 *
 * prints the address, then a line per visit, and the count when it is
 * stopped; `GET /count` has the count for a test that is not JavaScript,
 * and one that is takes `serveOutside` and `sealedFor`. A browser finds no
 * peer on the loopback: for the peer connections give the machine's own
 * address as `host`. The name server answers `host` for the names under
 * `acme.test`, for a device or a resolver that is told to ask it.
 */
import { createHash } from 'node:crypto'
import { createSocket } from 'node:dgram'
import { createServer } from 'node:http'
import { createServer as createDoor } from 'node:net'
import { fileURLToPath } from 'node:url'
import { files, sealed } from './fixtures.mjs'

/** What the names of the ways end in: nobody has them outside (RFC 6761). */
const NAMES = 'acme.test'

/** sealed.html with every way out leading to `address`, or to a name that ends in `names` (with the port). */
export const sealedFor = (address, names = `${NAMES}:${new URL(address).port}`) =>
  files[sealed.path].bytes.toString().replaceAll(sealed.placeholder, address).replaceAll(sealed.names, names)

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

/** The name in a TLS client's first message, which it says before any request (RFC 6066); null for a bare address, and for a message that is cut short. */
function helloName(hello) {
  try {
    let at = 43
    at += 1 + hello.readUInt8(at)
    at += 2 + hello.readUInt16BE(at)
    at += 1 + hello.readUInt8(at)
    const end = at + 2 + hello.readUInt16BE(at)
    for (at += 2; at < end; at += 4 + hello.readUInt16BE(at + 2)) {
      if (hello.readUInt16BE(at) === 0) return hello.toString('latin1', at + 9, at + 9 + hello.readUInt16BE(at + 7))
    }
  } catch {
    // Read past its end: whoever wrote it is no TLS client.
  }
  return null
}

/** A name server's answer (RFC 1035) and the name asked for: `address` when it is under `names`, else no such name. */
function lookup(request, address) {
  const labels = []
  let at = 12
  while (request[at]) {
    labels.push(request.toString('latin1', at + 1, at + 1 + request[at]))
    at += 1 + request[at]
  }
  if (at + 5 > request.length) return { name: null, answer: null }
  const name = labels.join('.').toLowerCase()
  const known = name.endsWith(`.${NAMES}`)
  const answered = known && request.readUInt16BE(at + 1) === 1
  const head = Buffer.from(request.subarray(0, at + 5))
  head.writeUInt16BE(0x8400 | (request.readUInt16BE(2) & 0x0100) | (known ? 0 : 3), 2)
  head.writeUInt16BE(answered ? 1 : 0, 6)
  head.writeUInt32BE(0, 8)
  const record = [0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, ...address.split('.').map(Number)]
  return { name: known ? name : null, answer: answered ? Buffer.concat([head, Buffer.from(record)]) : head }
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
 * Serves HTTP, WebSocket, STUN and names on one port, and names on the port
 * `dns` too, which the answer gives. `came` has every visit in order:
 * `connection` for one that opens, `hello <name>` for the first words of a
 * TLS client, `GET /fetch`, `stun`, `name <name>` for a lookup. `count()`
 * sums them up: `bare` are the connections with no request, `names` what
 * lookups and hellos said. `page` is sealed.html with a host's headers, and
 * `<page>open` without them, for a plain browser.
 *
 * @param {{ host?: string, port?: number, dns?: number | null, visit?: (what: string) => void }} [options]
 */
export async function serveOutside({ host = '127.0.0.1', port = 0, dns = null, visit = () => {} } = {}) {
  const came = []
  const see = (what) => {
    came.push(what)
    visit(what)
  }
  /** Socket → whether a request came by it. */
  const opened = new Map()
  const count = () => ({
    connections: opened.size,
    bare: [...opened.values()].filter((asked) => !asked).length,
    names: [...new Set(came.flatMap((what) => /^(?:name|hello) (.+)/.exec(what)?.[1] ?? []))],
    visits: came.filter((what) => what !== 'connection'),
  })
  const http = createServer((request, response) => {
    if (request.url === '/count') {
      // Whoever asks is the test: neither it nor its connection counts.
      opened.delete(request.socket)
      response.writeHead(200, { 'content-type': 'application/json', connection: 'close' })
      response.end(JSON.stringify(count()))
      return
    }
    opened.set(request.socket, true)
    see(`${request.method} ${request.url}`)
    const [type, body] = BODIES[request.url.split('.').pop()] ?? ['text/html', '<h1>Outside</h1>']
    response.writeHead(200, { 'content-type': type, 'access-control-allow-origin': '*', 'cache-control': 'no-store' })
    response.end(body)
  })
  const open = new Set()
  const door = createDoor((socket) => {
    see('connection')
    opened.set(socket, false)
    open.add(socket)
    socket.on('close', () => open.delete(socket))
    socket.on('error', () => {})
    let first = Buffer.alloc(0)
    const listen = (chunk) => {
      first = Buffer.concat([first, chunk])
      if (first[0] === 0x16) {
        if (first.length < 5 || first.length < 5 + first.readUInt16BE(3)) return
        const name = helloName(first)
        see(name ? `hello ${name}` : 'hello')
        socket.destroy()
        return
      }
      socket.off('data', listen)
      socket.pause()
      http.emit('connection', socket)
      socket.unshift(first)
      socket.resume()
    }
    socket.on('data', listen)
  })
  http.on('upgrade', (request, socket) => {
    opened.set(socket, true)
    see(`${request.method} ${request.url}`)
    const key = `${request.headers['sec-websocket-key']}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`
    const accept = createHash('sha1').update(key).digest('base64')
    socket.write(
      `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
    )
  })
  const answersOn = (socket) =>
    socket.on('message', (request, from) => {
      if (request.length < 12) return
      let answer = null
      if (request.readUInt32BE(4) === 0x2112a442) {
        see('stun')
        if (request.length >= 20 && request.readUInt16BE(0) === 1) answer = bound(request, from)
      } else {
        const asked = lookup(request, host)
        if (asked.name) see(`name ${asked.name}`)
        answer = asked.answer
      }
      if (answer) socket.send(answer, from.port, from.address)
    })
  const { stun: udp, bind } = await bothOn(door, host, port)
  answersOn(udp)
  const closing = [door, udp]
  let asks = bind
  if (dns !== null) {
    const names = createSocket('udp4')
    await new Promise((done, failed) => names.once('error', failed).bind(dns, host, done))
    closing.push(answersOn(names))
    asks = names.address().port
  }
  const address = `http://${host}:${bind}/`
  const pages = createServer((request, response) => {
    const headers = request.url === '/' ? sealed.headers : {}
    response.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store', ...headers })
    response.end(sealedFor(address))
  })
  await new Promise((done, failed) => pages.once('error', failed).listen(0, host, done))
  const close = async () => {
    for (const socket of open) socket.destroy()
    pages.closeAllConnections()
    await Promise.all([...closing, pages].map((it) => new Promise((done) => it.close(done))))
  }
  return { address, page: `http://${host}:${pages.address().port}/`, dns: asks, came, count, close }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [host, port, dns] = process.argv.slice(2)
  const outside = await serveOutside({
    host,
    port: Number(port ?? 0),
    dns: dns === undefined ? null : Number(dns),
    visit: (what) => console.log(what),
  })
  console.log(outside.address)
  console.log(`names under ${NAMES}: UDP port ${outside.dns}`)
  console.log(`sealed.html for a plain browser: ${outside.page} with a host's headers, ${outside.page}open without`)
  process.on('SIGINT', () => {
    console.log(JSON.stringify(outside.count(), null, 2))
    process.exit()
  })
}
