// A team and four people, each on an engine of their own, with the real identity, identity-oidc, oauth, secrets and
// http, and a real sign-in provider that start.sh has started. It says "ALL OK", or what was bad.
//
//   PROVIDER=keycloak|authentik  ADMIN_PASSWORD, ADMIN_TOKEN (as for start.sh)
//   ENGINE_BIN  WORKERS (a folder with the five programs)  SDK_DIR (iii-sdk from npm)
//
// It takes about seven minutes: tokens have to end, and that is what is looked at.
import { spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { stripVTControlCharacters } from 'node:util'
import { browser, CLIENT, issued, PEOPLE, providers, relay, renew, secrets } from './providers.mjs'

const { ENGINE_BIN, WORKERS, SDK_DIR, PROVIDER } = process.env
const { registerWorker } = await import(pathToFileURL(join(SDK_DIR, 'dist/index.mjs')).href)
const PORTS = Number(process.env.PORTS ?? 29860) // the first of fifty
const root = mkdtempSync(join(tmpdir(), 'identity-oidc-try-'))
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let bad = 0
/** For the log: without what a machine shows, which is a token and would leave no room for the reason. */
const said = (value, most) => JSON.stringify(value, (key, of) => (key === 'shown' ? undefined : of))?.slice(0, most)
/** Not on the team. Any other code means that nobody can say now. */
const isOut = (answer) => ['NOT_A_MEMBER', 'SIGN_IN_REQUIRED'].includes(answer.code)
const check = (what, good, shown) => {
  if (!good) bad++
  console.log(good ? 'ok  ' : 'BAD ', what, good ? '' : said(shown, 600))
}
const claims = (token) => JSON.parse(Buffer.from(token.split('.')[1], 'base64url'))

async function until(what, test, seconds = 30, pause = 150) {
  let last
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(pause)) {
    last = await test()
    if (last?.good) return last.value
  }
  throw new Error(`timed out: ${what}: ${said(last?.value, 400)}`)
}

const machines = []
class Machine {
  constructor(name, port) {
    Object.assign(this, {
      name,
      port,
      web: port + 1,
      url: `ws://127.0.0.1:${port}`,
      host: `127.0.0.1:${port}`,
      folder: join(root, name),
      running: [],
    })
    mkdirSync(this.folder)
    machines.push(this)
  }
  start(name, program, args) {
    const out = openSync(join(this.folder, `${name}.log`), 'a')
    const env = {
      HOME: this.folder,
      PATH: process.env.PATH,
      LANG: 'C.UTF-8',
      III_TELEMETRY_ENABLED: 'false',
      III_URL: this.url,
    }
    this.running.push(spawn(program, args, { cwd: this.folder, env, stdio: ['ignore', out, out] }))
  }
  /** `{ ok }` or `{ code, message }`. */
  async call(function_id, payload = {}, from = this.person) {
    try {
      return { ok: await from.call({ function_id, payload, timeoutMs: 20_000 }) }
    } catch (error) {
      return { code: error.code ?? error.name, message: String(error.message).slice(0, 300) }
    }
  }
  async get(id, payload) {
    const answer = await this.call(id, payload)
    if (!('ok' in answer)) throw new Error(`${id} on ${this.name}: ${answer.code} ${answer.message}`)
    return answer.ok
  }
  ready = (id, test = () => true) =>
    until(`${id} on ${this.name}`, async () => {
      const answer = await this.call(id)
      return { good: 'ok' in answer && test(answer.ok), value: answer.ok ?? answer }
    })
  async boot(member) {
    const write = (name, text) => writeFileSync(join(this.folder, name), text)
    write(
      'config.yaml',
      `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${this.port} }\n`,
    )
    write('identity.yaml', `provider: "${member ? '' : 'oidc'}"\n`) // a member's machine finds the only one itself
    write('http.yaml', `host: 127.0.0.1\nport: ${this.web}\n`)
    this.start('engine', ENGINE_BIN, ['--no-update-check', '-c', 'config.yaml'])
    this.person = registerWorker(this.url, { workerName: 'iii-cli:call' })
    this.kanban = registerWorker(this.url, { workerName: 'kanban' })
    await this.ready('engine::functions::list')
    const worker = (name, ...args) => this.start(name, join(WORKERS, name), args)
    worker('secrets')
    worker('identity', '--config', 'identity.yaml')
    worker('identity-oidc')
    if (member) {
      worker('http', '--config', 'http.yaml')
      worker('oauth')
    }
    await this.ready('secrets::status')
    await this.ready('identity::servers::list')
    await until(`identity-oidc on ${this.name}`, async () => {
      const value = await this.call('identity-oidc::token', { audience: 'a.example' })
      return { good: value.code === 'NOT_ALLOWED', value }
    })
    if (member) {
      await this.ready('http::status', (status) => status.port === this.web)
      await this.ready('oauth::tokens::list')
    }
    return this
  }
  async set(id, changes) {
    const value = (await this.get('configuration::get', { id })).value
    await this.get('configuration::set', { id, value: { ...value, ...changes } })
  }
  /** What a worker here gets to show a team's server. */
  token = async (team) => await this.call('identity::token', { server: team.host }, this.kanban)
  /** Every file of this machine: `[path, text]`. */
  files(folder = this.folder) {
    return readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
      const path = join(folder, entry.name)
      return entry.isDirectory()
        ? this.files(path)
        : entry.isFile()
          ? [[path.slice(root.length), readFileSync(path, 'latin1')]]
          : []
    })
  }
  async stop() {
    for (const child of this.running.reverse()) {
      child.kill('SIGTERM')
      for (let i = 0; i < 20 && child.exitCode === null && child.signalCode === null; i++) await sleep(100)
      child.kill('SIGKILL')
    }
  }
}

try {
  console.log(`provider: ${PROVIDER}`)
  await relay(PROVIDER)
  const team = new Machine('team', PORTS)
  const people = Object.fromEntries(PEOPLE.map(([name], i) => [name, new Machine(name, PORTS + 10 + i * 10)]))
  const members = Object.values(people)
  const redirects = members.map((m) => `http://127.0.0.1:${m.web}/oauth/callback/team`)
  const [provider] = await Promise.all([
    providers[PROVIDER]({ redirects }),
    team.boot(false),
    ...members.map((m) => m.boot(true)),
  ])
  console.log(`issuer: ${provider.issuer}`)

  // As the README says it, on both sides.
  await team.get('identity::team::setup', { name: 'clara', url: team.url })
  await team.set('identity-oidc', {
    issuer: provider.issuer,
    client_id: CLIENT,
    allowed_groups: ['ops'],
    admin_groups: ['admins'],
  })
  await Promise.all(
    members.map(async (m) => {
      await m.set('oauth', {
        providers: { team: { issuer: provider.issuer, client_id: CLIENT } },
        tokens: {
          [`identity-oidc::${team.host}`]: {
            provider: 'team',
            scopes: ['openid', 'profile', 'offline_access'],
            readers: ['identity-oidc'],
          },
        },
      })
      await m.ready('oauth::tokens::list', (list) => list.tokens?.length === 1)
    }),
  )

  const join_ = (m) => m.call('identity::join', { url: team.url })
  let r = await join_(people.ada)
  check('before the sign-in: Ada is told to sign in', r.code === 'SIGN_IN_REQUIRED', r)

  const windows = {}
  const signIn = async (name) => {
    const m = people[name]
    const started = await m.get('identity-oidc::sign_in', { server: team.host })
    const window = (windows[name] = browser())
    const page = await until(`the page of oauth for ${name}`, async () => {
      const page = await window.go(started.url)
      return { good: page.status !== 404, value: page }
    })
    const [host] = [new URL(provider.issuer).hostname]
    check(
      `${name}: the page names the worker that asks and the provider`,
      page.text.includes('identity-oidc') && page.text.includes(host),
      page.status,
    )
    const address = page.text.match(/<a href="([^"]+)"/)?.[1].replaceAll('&amp;', '&')
    const back = (url) => url.startsWith(`http://127.0.0.1:${m.web}/`)
    const end = await window.go((await provider.login(window, address, name, back)).next)
    check(`${name} signed in at the provider`, end.text.includes('Signed in'), [
      end.status,
      end.text.match(/<h1>[^<]*/)?.[0],
    ])
  }
  await Promise.all(Object.keys(people).map(signIn))
  if (bad) throw new Error('not everybody could sign in')

  r = await join_(people.ada)
  check('Ada, of an allowed group, is on the team', r.ok?.name === 'ada' && r.ok.provider === 'oidc', r)
  r = await join_(people.bo)
  check('Bo is too', r.ok?.name === 'bo', r)
  r = await join_(people.gil)
  check('Gil, of another group, stays out', r.code === 'NOT_A_MEMBER', r)
  check(
    'and the log says why',
    team.files().some(([path, text]) => path.endsWith('.log') && text.includes('allowed_groups')),
    'not in the log',
  )

  const verify = async (m) => {
    const shown = await m.token(team)
    return shown.ok
      ? { shown: shown.ok.token, ...(await team.call('identity::verify', { token: shown.ok.token })) }
      : shown
  }
  const before = await verify(people.ada)
  check("what Ada's machine shows is Ada, and no admin", before.ok?.name === 'ada' && before.ok.admin === false, before)
  r = await verify(people.bo)
  check("Bo, of the admins' group, is one", r.ok?.name === 'bo' && r.ok.admin === true, r)
  if (!before.shown || !r.shown) throw new Error('nobody to go on with')
  // The sign-in's ID token and the newest one, which is left out while it is the same.
  const parts = (shown) => {
    const [first, newest] = shown.split('~')
    return [first, newest || first]
  }
  const signedIn = claims(parts(before.shown)[0])
  console.log(`     an ID token's claims: ${Object.keys(signedIn).join(', ')}`)

  // Renewed by oauth, two minutes before its end.
  const renewed = await until(
    'a renewed ID token',
    async () => {
      const value = await verify(people.ada)
      return { good: value.shown && claims(parts(value.shown)[1]).iat > signedIn.iat, value }
    },
    60,
  )
  const newest = claims(parts(renewed.shown)[1])
  check(
    `after a renewal Ada is still Ada, on the same machine (nonce in the new token: ${'nonce' in newest})`,
    renewed.ok?.name === 'ada' && renewed.ok.machine === before.ok?.machine,
    renewed,
  )
  check('the first ID token stays beside it', parts(renewed.shown)[0] === parts(before.shown)[0], 'another one')
  check(
    'the renewed one has no nonce, or the same',
    newest.nonce === undefined || newest.nonce === signedIn.nonce,
    'another one',
  )

  // The provider signs with a new key, of another kind, and doesn't list the old one any more. Dan signed in with the
  // old one, and was never on the team.
  await provider.rotate()
  const began = Date.now()
  const algorithm = (token) => JSON.parse(Buffer.from(token.split('.')[0], 'base64url')).alg
  const other = await until(
    'a token signed with the new key',
    async () => {
      const value = await verify(people.ada)
      return { good: value.ok && algorithm(parts(value.shown)[1]) === 'ES256', value }
    },
    240,
    1000,
  ).catch((error) => ({ message: error.message }))
  check(
    `after the provider changed its key a known machine stays in (${Math.round((Date.now() - began) / 1000)} s)`,
    other.ok?.name === 'ada' && other.ok.machine === before.ok?.machine,
    other,
  )
  const listed = await (
    await fetch(
      (
        await (await fetch(`${provider.issuer.replace(/\/$/, '')}/.well-known/openid-configuration`)).json()
      ).jwks_uri,
    )
  ).json()
  const old = JSON.parse(Buffer.from(parts(before.shown)[0].split('.')[0], 'base64url')).kid
  check(
    "and the provider doesn't list the first token's key any more",
    !listed.keys.some((key) => key.kid === old),
    listed.keys.map((key) => key.kid),
  )
  const dans = await until(
    "Dan's first sign-in is refused",
    async () => {
      const value = await join_(people.dan)
      return { good: value.code === 'NOT_A_MEMBER', value }
    },
    240,
    1000,
  ).catch((error) => ({ message: error.message }))
  check('a machine the team never saw is refused', dans.code === 'NOT_A_MEMBER', dans)
  await signIn('dan')
  // The team's server asks for newer keys twice a minute at most.
  const dan = await until(
    'Dan joins',
    async () => {
      const value = await join_(people.dan)
      return { good: value.ok, value }
    },
    45,
    1000,
  ).catch((error) => ({ message: error.message }))
  check('and gets in after signing in again', dan.ok?.name === 'dan', dan)

  // Bo signs out at the provider. How long this lasts is the provider's to say, so it is measured while the rest goes on.
  const bos = await until(
    'Bo is on the team',
    async () => {
      const value = await verify(people.bo)
      return { good: value.ok, value }
    },
    45,
    1000,
  )
  console.log(`     Bo signs out at the provider (${await provider.signOut(windows.bo, 'bo', parts(bos.shown)[1])})`)
  const signedOut = Date.now()
  let since
  const bosEnd = until(
    'Bo stays out',
    async () => {
      const value = await verify(people.bo)
      if (value.ok) since = undefined
      else since ??= Date.now()
      return { good: since && Date.now() - since > 40_000, value }
    },
    170,
    2000,
  ).then(
    (value) => `out after ${Math.round((since - signedOut) / 1000)} s (${value.code})`,
    () => 'still let in after 170 s, with renewed tokens',
  )

  // Out of the group, out of the team as soon as the token is renewed.
  await provider.leave('ada', 'ops')
  const left = Date.now()
  let last
  const out = await until(
    'Ada stays out',
    async () => {
      const value = await verify(people.ada)
      if (value.shown) last = value.shown
      return { good: value.code === 'NOT_A_MEMBER', value }
    },
    240,
    1000,
  ).catch((error) => ({ message: error.message }))
  check(
    `out of the group, Ada is off the team (after ${Math.round((Date.now() - left) / 1000)} s, ${out.code})`,
    out.code === 'NOT_A_MEMBER',
    out,
  )
  check(
    "for the renewed token doesn't name the group any more",
    last && !(claims(parts(last)[1]).groups ?? []).includes('ops'),
    last && claims(parts(last)[1]).groups,
  )
  r = await verify(people.dan)
  check('Dan is still on it', r.ok?.name === 'dan', r)

  // One machine is signed out where it stands, as the README says.
  const lastOf = (person) => issued[person]?.at(-1)?.refresh
  const tokenBefore = lastOf('dan')
  const keptBefore = tokenBefore && (await provider.kept('dan', tokenBefore))
  const removed = await people.dan.call('oauth::tokens::remove', { token: `identity-oidc::${team.host}` })
  console.log(`     what oauth::tokens::remove answers: ${JSON.stringify(removed)}`)
  check(
    'oauth removes the sign-in, and says that it ended at the provider',
    removed.ok?.ended_at_provider === true,
    removed,
  )
  if (tokenBefore) {
    // The same request with somebody's token that wasn't removed, so that a refusal means something.
    const gils = await renew(provider.issuer, lastOf('gil'))
    check('the provider renews a token that was not removed', gils.status === 200, gils)
    const dans2 = await renew(provider.issuer, tokenBefore)
    check(
      `it refuses the removed one (${dans2.status} ${dans2.error})`,
      dans2.status === 400 && dans2.error === 'invalid_grant',
      dans2,
    )
    const keptAfter = await provider.kept('dan', tokenBefore)
    console.log(
      `     Dan's sign-ins at the provider: ${JSON.stringify(keptBefore)}, after the removal ${JSON.stringify(keptAfter)}`,
    )
    check('and has that sign-in no more', keptAfter.all < keptBefore.all && !keptAfter.this, keptAfter)
  }
  r = await verify(people.dan)
  check('that machine is off the team at once', !r.ok && r.code === 'SIGN_IN_REQUIRED', r)
  await signIn('dan')
  r = await verify(people.dan)
  check('and on it again after signing in again', r.ok?.name === 'dan', r)

  // The account is turned off.
  await provider.turnOff('dan')
  const offAt = Date.now()
  const off = await until(
    'Dan stays out',
    async () => {
      const value = await verify(people.dan)
      return { good: isOut(value), value }
    },
    240,
    1000,
  ).catch((error) => ({ message: error.message }))
  check(
    `with the account turned off, Dan is off the team (after ${Math.round((Date.now() - offAt) / 1000)} s, ${off.code})`,
    isOut(off),
    off,
  )
  console.log(`     after signing out at the provider, Bo: ${await bosEnd}`)
  if (provider.revoke) {
    r = await verify(people.bo)
    check('Bo is still on it before their access is revoked', r.ok?.name === 'bo', r)
    await provider.revoke('bo')
    const revokedAt = Date.now()
    const gone = await until(
      'Bo stays out',
      async () => {
        const value = await verify(people.bo)
        return { good: isOut(value), value }
      },
      170,
      1000,
    ).catch((error) => ({ message: error.message }))
    check(
      `with the access revoked, Bo is off the team (after ${Math.round((Date.now() - revokedAt) / 1000)} s, ${gone.code})`,
      isOut(gone),
      gone,
    )
  }

  // What nobody may find in a file or a log.
  const seen = Object.entries({ before, bos, renewed, other, r })
    .filter(([, v]) => v.shown)
    .flatMap(([when, v]) =>
      parts(v.shown).map((token, i) => [`${when} ${i ? 'newest' : 'first'}`, token.split('.')[2]]),
    )
  seen.push(...secrets.map((value, i) => [`password ${i}`, value]))
  for (const [who, all] of Object.entries(issued))
    all.forEach((tokens, i) => {
      for (const kind of ['access', 'refresh'])
        if (tokens[kind]) seen.push([`${kind} token ${i} of ${who}`, tokens[kind].split('.').at(-1)])
    })
  check(
    'access and renewal tokens are among it',
    seen.filter(([what]) => what.startsWith('refresh')).length >= 5,
    seen.map(([what]) => what),
  )
  check(
    'there is something to look for',
    seen.length > 8 && seen.every(([, value]) => value?.length > 30),
    seen.map(([what, value]) => [what, value?.length]),
  )
  for (const m of machines) {
    const found = m
      .files()
      .flatMap(([path, text]) => seen.filter(([, value]) => text.includes(value)).map(([what]) => `${what} in ${path}`))
    check(`no token and no password in the files and logs of ${m.name}`, !found.length, found)
  }
} catch (error) {
  bad++
  console.log('ERROR', error.message)
} finally {
  if (bad)
    for (const m of machines)
      for (const name of ['identity', 'identity-oidc', 'oauth', 'http', 'engine']) {
        let log = ''
        try {
          log = stripVTControlCharacters(readFileSync(join(m.folder, `${name}.log`), 'utf8')).replace(
            /ey[\w-]{20,}(\.[\w-]+)*/g,
            '<token>',
          )
        } catch {}
        if (log) console.log(`-- ${name} of ${m.name}\n${log.slice(-1800)}`)
      }
  await Promise.all(machines.map((m) => m.stop()))
  if (process.env.KEEP) console.log(`kept: ${root}`)
  else rmSync(root, { recursive: true, force: true })
}
console.log(bad ? `${bad} BAD` : 'ALL OK')
process.exit(bad ? 1 : 0)
