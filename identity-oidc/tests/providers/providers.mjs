// Sets up a sign-in provider with made-up people, who sign in the way a browser does: pages, forms and cookies.
// Every password and key is new on each run.
import { randomBytes } from 'node:crypto'
import { createServer, request } from 'node:http'

// This one's own, from before the SDK is loaded: these requests are a person's browser, not a worker's.
const { fetch } = globalThis

export const CLIENT = 'iii-team'
/** How long the provider's ID tokens last, in seconds. `oauth` renews one two minutes before its end. */
const LASTS = 130
const secret = () => randomBytes(18).toString('hex')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
export const PEOPLE = [
  ['ada', 'Ada', ['ops']],
  ['bo', 'Bo', ['ops', 'admins']],
  ['gil', 'Gil', ['guests']],
  ['dan', 'Dan', ['ops']],
]
const passwords = Object.fromEntries(PEOPLE.map(([name]) => [name, secret()]))
export const secrets = Object.values(passwords)

/** What the provider gave each person, newest last. Kept to be looked for in files, and to be tried again. */
export const issued = {}

/** Where everybody finds the provider, and where start.sh put it: the relay is in between. */
const PORTS = { keycloak: [8081, 8080], authentik: [9000, 9001] }

/** Stands in front of the provider at the address everybody uses, and takes note of the tokens. Nothing is changed. */
export function relay(provider) {
  const [port, behind] = PORTS[provider]
  const to = `http://127.0.0.1:${behind}`
  const target = new URL(to)
  const server = createServer((asked, answer) => {
    const { 'accept-encoding': _, ...headers } = asked.headers
    const onward = request(
      { host: target.hostname, port: target.port, method: asked.method, path: asked.url, headers },
      (got) => {
        const body = []
        got.on('data', (part) => body.push(part))
        got.on('end', () => {
          const all = Buffer.concat(body)
          if (/\/token\/?$/.test(new URL(asked.url, to).pathname)) {
            try {
              const { access_token: access, refresh_token: refresh, id_token: id } = JSON.parse(all)
              const who = JSON.parse(Buffer.from(id.split('.')[1], 'base64url')).preferred_username
              ;(issued[who] ??= []).push({ access, refresh })
            } catch {}
          }
          answer.writeHead(got.statusCode, got.rawHeaders).end(all)
        })
      },
    )
    onward.on('error', () => answer.destroy())
    asked.pipe(onward)
  })
  return new Promise((ready) =>
    server.listen(port, '127.0.0.1', () => {
      server.unref()
      ready()
    }),
  )
}

/** What the provider answers to a renewal: its status, and the error's name. Never the tokens. */
export async function renew(issuer, refresh) {
  const { token_endpoint } = await ask('GET', `${issuer.replace(/\/$/, '')}/.well-known/openid-configuration`)
  const answer = await fetch(token_endpoint, {
    method: 'POST',
    body: new URLSearchParams({ grant_type: 'refresh_token', client_id: CLIENT, refresh_token: refresh }),
    signal: AbortSignal.timeout(20_000),
  })
  const said = await answer.json().catch(() => ({}))
  return { status: answer.status, error: said.error }
}

async function ask(method, url, { body, form, bearer } = {}) {
  const headers = { accept: 'application/json' }
  if (bearer) headers.authorization = `Bearer ${bearer}`
  if (body) headers['content-type'] = 'application/json'
  const send = () =>
    fetch(url, {
      method,
      headers,
      body: form ? new URLSearchParams(form) : body && JSON.stringify(body),
      signal: AbortSignal.timeout(20_000),
    })
  // A provider that still starts (503), or starts again (refused), has done nothing with the request.
  let answer
  for (const end = Date.now() + 180_000; ; await sleep(1500)) {
    try {
      answer = await send()
    } catch (error) {
      if (Date.now() < end && ['ECONNREFUSED', 'ECONNRESET', 'UND_ERR_SOCKET'].includes(error.cause?.code)) continue
      throw error
    }
    if (answer.status !== 503 || Date.now() > end) break
  }
  const text = await answer.text()
  if (!answer.ok)
    throw new Error(`${method} ${new URL(url).pathname}: ${answer.status} ${form ? '' : text.slice(0, 300)}`)
  return text && (answer.headers.get('content-type') ?? '').includes('json') ? JSON.parse(text) : undefined
}

async function until(what, get, seconds) {
  let last
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(1500)) {
    try {
      const got = await get()
      if (got) return got
    } catch (error) {
      last = error
    }
  }
  throw new Error(`${what} did not come up: ${last?.message ?? 'nothing yet'}`)
}

/** A browser without a window: follows redirects one by one and keeps the cookies of each path. */
export function browser() {
  const jar = new Map()
  const go = async (url, { form, json, headers = {} } = {}) => {
    const at = new URL(url)
    const cookie = [...jar.values()]
      .filter((c) => c.origin === at.origin && at.pathname.startsWith(c.path))
      .map((c) => `${c.name}=${c.value}`)
      .join('; ')
    const answer = await fetch(at, {
      method: form || json ? 'POST' : 'GET',
      redirect: 'manual',
      signal: AbortSignal.timeout(20_000),
      headers: { ...headers, ...(cookie && { cookie }), ...(json && { 'content-type': 'application/json' }) },
      body: form ? new URLSearchParams(form) : json && JSON.stringify(json),
    })
    for (const line of answer.headers.getSetCookie()) {
      const [pair, ...rest] = line.split(';').map((part) => part.trim())
      const [name, value] = [pair.slice(0, pair.indexOf('=')), pair.slice(pair.indexOf('=') + 1)]
      const path = rest.find((part) => /^path=/i.test(part))?.slice(5) || '/'
      const key = `${at.origin} ${path} ${name}`
      if (!value || rest.some((part) => /^max-age=0$/i.test(part))) jar.delete(key)
      else jar.set(key, { origin: at.origin, path, name, value })
    }
    const next = answer.headers.get('location')
    return {
      status: answer.status,
      url: at.href,
      next: next && new URL(next, at).href,
      text: await answer.text(),
      cookie: (name) => [...jar.values()].find((c) => c.origin === at.origin && c.name === name)?.value,
    }
  }
  const follow = async (url, stop = () => false, options) => {
    let page = await go(url, options)
    for (let i = 0; page.next && !stop(page.next); i++) {
      if (i > 15) throw new Error('redirected without an end')
      page = await go(page.next)
    }
    return page
  }
  return { go, follow }
}

const plain = (text) =>
  text.replaceAll('&amp;', '&').replaceAll('&#x3D;', '=').replaceAll('&#39;', "'").replaceAll('&quot;', '"')

async function keycloak({ redirects }) {
  const at = `http://127.0.0.1:${PORTS.keycloak[0]}`
  const admin = () =>
    ask('POST', `${at}/realms/master/protocol/openid-connect/token`, {
      form: { grant_type: 'password', client_id: 'admin-cli', username: 'admin', password: process.env.ADMIN_PASSWORD },
    }).then((r) => r.access_token)
  await until('Keycloak', admin, 150)
  const groups = {
    name: 'groups',
    protocol: 'openid-connect',
    protocolMapper: 'oidc-group-membership-mapper',
    config: { 'claim.name': 'groups', 'full.path': 'false', 'id.token.claim': 'true', 'access.token.claim': 'true' },
  }
  // As the README says: a public client, the code flow and PKCE.
  const client = {
    clientId: CLIENT,
    enabled: true,
    publicClient: true,
    standardFlowEnabled: true,
    directAccessGrantsEnabled: false,
    redirectUris: redirects,
    attributes: { 'pkce.code.challenge.method': 'S256', 'post.logout.redirect.uris': '+' },
    protocolMappers: [groups],
  }
  await ask('POST', `${at}/admin/realms`, {
    bearer: await admin(),
    body: {
      realm: 'work',
      enabled: true,
      sslRequired: 'none',
      accessTokenLifespan: LASTS,
      groups: ['ops', 'admins', 'guests'].map((name) => ({ name })),
      clients: [client],
      users: PEOPLE.map(([username, name, of]) => ({
        username,
        enabled: true,
        email: `${username}@example.com`,
        emailVerified: true,
        firstName: name,
        lastName: 'Example',
        groups: of.map((group) => `/${group}`),
        realmRoles: ['default-roles-work'],
        credentials: [{ type: 'password', value: passwords[username], temporary: false }],
      })),
    },
  })
  const api = async (method, path, body) =>
    ask(method, `${at}/admin/realms/work${path}`, { bearer: await admin(), body })
  return {
    issuer: `${at}/realms/work`,
    async login(browser, address, person, back) {
      const form = await browser.follow(address, back)
      const action =
        form.text.match(/<form[^>]*id="kc-form-login"[^>]*action="([^"]+)"/)?.[1] ??
        form.text.match(/action="([^"]*login-actions[^"]*)"/)?.[1]
      if (!action) throw new Error(`Keycloak showed no sign-in form (${form.status})`)
      return browser.follow(plain(action), back, {
        form: { username: person, password: passwords[person], credentialId: '' },
      })
    },
    async leave(person, group) {
      const [user] = await api('GET', `/users?username=${person}&exact=true`)
      const of = await api('GET', `/users/${user.id}/groups`)
      await api('DELETE', `/users/${user.id}/groups/${of.find((g) => g.name === group).id}`)
    },
    // As the sign-out link of an app does it, in the browser the person signed in with.
    async signOut(browser, person, idToken) {
      const page = await browser.follow(
        `${at}/realms/work/protocol/openid-connect/logout?${new URLSearchParams({ id_token_hint: idToken })}`,
      )
      const [user] = await api('GET', `/users?username=${person}&exact=true`)
      return `${page.status}, sessions left: ${(await api('GET', `/users/${user.id}/sessions`)).length}`
    },
    /** How many sign-ins with offline_access Keycloak has for them, and whether this token's is one. */
    async kept(person, refresh) {
      const [user] = await api('GET', `/users?username=${person}&exact=true`)
      const [client] = await api('GET', `/clients?clientId=${CLIENT}`)
      const all = await api('GET', `/users/${user.id}/offline-sessions/${client.id}`)
      const { sid } = JSON.parse(Buffer.from(refresh.split('.')[1], 'base64url'))
      return { all: all.length, this: all.some(({ id }) => id === sid) }
    },
    /** Users → Consents → Revoke. */
    async revoke(person) {
      const [user] = await api('GET', `/users?username=${person}&exact=true`)
      await api('DELETE', `/users/${user.id}/consents/${CLIENT}`)
    },
    async turnOff(person) {
      const [user] = await api('GET', `/users?username=${person}&exact=true`)
      await api('PUT', `/users/${user.id}`, { ...user, enabled: false })
    },
    // A new key of another kind signs from now on, and the old one is gone.
    async rotate() {
      const realm = await api('GET', '')
      const all = await api('GET', '/components?type=org.keycloak.keys.KeyProvider')
      await api('POST', '/components', {
        name: 'new-key',
        providerId: 'ecdsa-generated',
        providerType: 'org.keycloak.keys.KeyProvider',
        parentId: realm.id,
        config: { priority: ['200'], enabled: ['true'], active: ['true'], ecdsaEllipticCurveKey: ['P-256'] },
      })
      const [found] = await api('GET', `/clients?clientId=${CLIENT}`)
      await api('PUT', `/clients/${found.id}`, {
        ...found,
        attributes: {
          ...found.attributes,
          'id.token.signed.response.alg': 'ES256',
          'access.token.signed.response.alg': 'ES256',
        },
      })
      await api('PUT', '', { ...realm, defaultSignatureAlgorithm: 'ES256' })
      for (const key of all.filter((key) => key.providerId === 'rsa-generated'))
        await api('DELETE', `/components/${key.id}`)
    },
  }
}

async function authentik({ redirects }) {
  const at = `http://127.0.0.1:${PORTS.authentik[0]}`
  const api = (method, path, body) => ask(method, `${at}/api/v3/${path}`, { body, bearer: process.env.ADMIN_TOKEN })
  const first =
    (path, test = () => true) =>
    async () =>
      (await api('GET', path)).results.find(test)
  const flow = async (slug) => (await until(`the flow ${slug}`, first(`flows/instances/?slug=${slug}`), 300)).pk
  const authorization_flow = await flow('default-provider-authorization-implicit-consent')
  const invalidation_flow = await flow('default-provider-invalidation-flow')
  await flow('default-authentication-flow')
  const signing_key = (
    await until(
      'its key',
      first('crypto/certificatekeypairs/?has_key=true&page_size=100', (k) => k.name.startsWith('authentik')),
      120,
    )
  ).pk
  const wanted = ['openid', 'profile', 'offline_access']
  const property_mappings = await until(
    'its scopes',
    async () => {
      const all = (await api('GET', 'propertymappings/provider/scope/?page_size=100')).results.filter((s) =>
        wanted.includes(s.scope_name),
      )
      return all.length === wanted.length && all.map((s) => s.pk)
    },
    120,
  )
  const lasts = `seconds=${LASTS}`
  const provider = await api('POST', 'providers/oauth2/', {
    name: CLIENT,
    client_id: CLIENT,
    client_type: 'public',
    authorization_flow,
    invalidation_flow,
    signing_key,
    property_mappings,
    redirect_uris: redirects.map((url) => ({ matching_mode: 'strict', url })),
    grant_types: ['authorization_code', 'refresh_token'],
    include_claims_in_id_token: true,
    access_token_validity: lasts,
  })
  await api('POST', 'core/applications/', { name: CLIENT, slug: CLIENT, provider: provider.pk })
  const [groups, users] = [{}, {}]
  for (const name of ['ops', 'admins', 'guests']) groups[name] = (await api('POST', 'core/groups/', { name })).pk
  for (const [username, name, of] of PEOPLE) {
    users[username] = (
      await api('POST', 'core/users/', {
        username,
        name: `${name} Example`,
        email: `${username}@example.com`,
        is_active: true,
        groups: of.map((group) => groups[group]),
        path: 'users',
        type: 'internal',
      })
    ).pk
    await api('POST', `core/users/${users[username]}/set_password/`, { password: passwords[username] })
  }
  return {
    issuer: `${at}/application/o/${CLIENT}/`,
    // Its pages are a program that asks this address for each step.
    async login(browser, address, person, back) {
      let page = await browser.follow(address, back)
      for (let i = 0; !page.next; i++) {
        const { pathname, search } = new URL(page.url)
        const slug = pathname.match(/^\/if\/flow\/([^/]+)\//)?.[1]
        if (!slug || i > 5) throw new Error(`Authentik showed something else: ${page.status} ${pathname}`)
        const step = `${at}/api/v3/flows/executor/${slug}/?query=${encodeURIComponent(search.slice(1))}`
        const read = async (answer) => {
          while (answer.next && !back(answer.next)) answer = await browser.go(answer.next)
          return JSON.parse(answer.text)
        }
        let shown = await read(await browser.go(step, { headers: { accept: 'application/json' } }))
        for (let k = 0; shown.component !== 'xak-flow-redirect'; k++) {
          const answers = {
            'ak-stage-identification': {
              uid_field: person,
              ...(shown.password_fields && { password: passwords[person] }),
            },
            'ak-stage-password': { password: passwords[person] },
            'ak-stage-user-login': { remember_me: false },
          }[shown.component]
          if (!answers || k > 6)
            throw new Error(`Authentik asks for ${shown.component}: ${JSON.stringify(shown.response_errors ?? {})}`)
          const csrf = (await browser.go(step, { headers: { accept: 'application/json' } })).cookie('authentik_csrf')
          shown = await read(
            await browser.go(step, {
              json: { component: shown.component, ...answers },
              headers: { accept: 'application/json', ...(csrf && { 'x-authentik-csrf': csrf }) },
            }),
          )
        }
        const to = new URL(shown.to, at).href
        if (back(to)) return { next: to }
        page = await browser.follow(to, back)
      }
      return page
    },
    leave: (person, group) => api('POST', `core/groups/${groups[group]}/remove_user/`, { pk: users[person] }),
    async signOut(browser, person) {
      const count = async () =>
        (await api('GET', `core/authenticated_sessions/?user__username=${person}`)).results.length
      const before = await count()
      await browser
        .go(`${at}/api/v3/flows/executor/default-invalidation-flow/?query=`, {
          headers: { accept: 'application/json' },
        })
        .then((page) => page.next && browser.follow(page.next))
      return `sessions before: ${before}, left: ${await count()}`
    },
    /** How many renewal tokens Authentik still takes from them. It doesn't tell which is which. */
    async kept(person) {
      const { results } = await api('GET', `oauth2/refresh_tokens/?user=${users[person]}&page_size=100`)
      return { all: results.filter(({ revoked }) => !revoked).length }
    },
    turnOff: (person) => api('PATCH', `core/users/${users[person]}/`, { is_active: false }),
    // It lists only the key it signs with, so the old one is gone at once.
    async rotate() {
      const key = await api('POST', 'crypto/certificatekeypairs/generate/', {
        common_name: 'new-key',
        validity_days: 30,
        alg: 'ecdsa',
      })
      await api('PATCH', `providers/oauth2/${provider.pk}/`, { signing_key: key.pk })
    },
  }
}

export const providers = { keycloak, authentik }
