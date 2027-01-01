// A stand-in for `ssh`: its other side is a folder on this machine, with a home
// and tools of its own. Runs what it is given there and leads ports there, and
// goes wrong as files in that folder tell it.
const fs = require('node:fs')
const net = require('node:net')
const path = require('node:path')
const { spawn } = require('node:child_process')

const there = __dirname
const file = (name) => path.join(there, name)
const told = (name) => fs.existsSync(file(name)) && fs.readFileSync(file(name), 'utf8')
const log = (line) => fs.appendFileSync(file('log'), `${line}\n`)
const args = process.argv.slice(2)
const at = args.indexOf('--')
const line = args[at + 2] ?? ''

if (args.includes('-G')) {
  process.stdout.write(told('resolves') || 'hostname 192.0.2.1\nport 22\nproxycommand none\n')
  process.exit(0)
}
fs.writeFileSync(file(`pids/${process.pid}`), 'ssh')

const refused = told('refused')
if (refused) {
  process.stderr.write(refused)
  process.exit(255)
}
if (told('silent')) setInterval(() => {}, 1000)
else setTimeout(connected, Number(told('slow') || 0))

function connected() {
  if (told('windows')) {
    if (line === 'echo %OS% $env:OS') console.log('Windows_NT $env:OS')
    else console.error("'sh' is not recognized as an internal or external command")
    process.exit(line.startsWith('echo') ? 0 : 1)
  }
  const forward = args.indexOf('-L')
  if (forward < 0) {
    if (args.includes('ClearAllForwardings=no')) process.exit(255)
    return run()
  }
  log('tunnel')
  const [, ours, , theirs] = args[forward + 1].split(':')
  const through = new Set()
  // Also what goes through already: a client keeps its connections.
  setInterval(() => told('mute') && through.forEach((near) => near.destroy()), 50).unref()
  const server = net.createServer((near) => {
    if (told('mute')) return near.destroy()
    through.add(near)
    near.on('close', () => through.delete(near))
    const far = net.connect(Number(theirs), '127.0.0.1')
    near.pipe(far).pipe(near)
    for (const [one, other] of [
      [near, far],
      [far, near],
    ]) {
      one.on('error', () => other.destroy())
      one.on('close', () => other.destroy())
    }
  })
  server.on('error', () => process.exit(255))
  server.listen(Number(ours), '127.0.0.1', () => {
    fs.writeFileSync(file('tunnel'), String(process.pid))
    run()
  })
}

function run() {
  const child = spawn('/bin/sh', ['-c', told('no-node') ? line.replace('command -v node', 'command -v no-such') : line], {
    env: {
      HOME: file('home'),
      PATH: '/usr/bin:/bin',
      ANDROID_HOME: file('sdk'),
      JAVA_HOME: file('jdk'),
      MACHINE: there,
      // Should a real tool ever be found, it reaches nothing.
      npm_config_offline: 'true',
      npm_config_registry: 'http://127.0.0.1:9',
      ADB_SERVER_SOCKET: 'tcp:127.0.0.1:9',
    },
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  fs.writeFileSync(file(`pids/${child.pid}`), 'remote')
  child.stdin.on('error', () => {})
  child.stdout.pipe(process.stdout)
  child.stderr.pipe(process.stderr)
  child.on('close', (code) => process.exit(code ?? 1))
  if (args.includes('-L')) return process.stdin.pipe(child.stdin)
  const chunks = []
  process.stdin.on('data', (chunk) => chunks.push(chunk))
  process.stdin.on('end', () => {
    let input = Buffer.concat(chunks)
    const mode = /^const mode = "(\w+)"/m.exec(input.toString())?.[1]
    log(mode ?? line.split('exec ').at(-1).replaceAll(/['"]/g, ''))
    if (mode) {
      const old = told('old-node')
      let script = input.toString()
      if (old) script = script.replace('process.versions.node', JSON.stringify(old))
      if (told('older')) script = script.replace('hubVersion = "0.26.1"', 'hubVersion = "0.25.0"')
      // The other side is a Mac, wherever this runs.
      const mac = 'Object.defineProperty(process, "platform", { value: "darwin" });\n'
      input = Buffer.from((told('linux') ? '' : mac) + script)
    }
    child.stdin.end(input)
  })
}
