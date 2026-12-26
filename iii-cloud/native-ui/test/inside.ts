/** The inside of an environment as iii cloud keeps it: its values, and what a change of one leaves behind. */
import { pageOfActs } from './acts'
import { answerConfig, type Configured, configured } from './config'
import type { Worker } from './fake'
import { type Built, built, changeGroup, kept, machinesOf } from './machines'
import { answerSettings, type Set as Settled } from './settings'
import { answerStore, type Stored } from './stores'
import { valuesOf } from './values'
import { answer, at, iso, type Json, MINUTE, NOW, whoAsks, writeDown } from './world'

export interface Kept {
  type: 'secret' | 'variable'
  value: string
  at: number
  by: string
}
export interface Inside {
  /** By environment and name: what is set. A secret's value is here to prove that it never comes out. */
  values: Record<string, Record<string, Kept>>
  /** What each name's readers do with another value. */
  applies: string | null
  activity: Json[]
  /** Who did what, where a page of it is asked for; missing: what the world has. */
  record?: Json[]
  save: 'ok' | 'role' | 'api_key'
  /** What the workers are told, by environment; one that isn't here is told nothing. */
  config: Record<string, Configured>
  /** The machines of an environment, by its id; one that isn't here has what world.ts says. */
  machines: Record<string, Built>
  stores: Record<string, Json[]>
  stored: Stored
  set: Settled
}
export const SECRET = 'sk_kept-in-the-cloud'
/** Every name of a project, by who reads it. */
const READ: Record<string, string[]> = {
  WAREHOUSE_URL: ['stock'],
  WAREHOUSE_KEY: ['stock'],
  GIFT_CARD_SIGNING_KEY: ['api', 'mailer'],
  LOG_LEVEL: ['api', 'mailer', 'stock'],
}
/** Who set each, and when; the others were set by Leo long ago. */
const SET: Record<string, [string, number]> = {
  'shop-prod HTTP_TIMEOUT_MS': ['Ana', at(-3, 10)],
  'shop-stg GIFT_CARD_SIGNING_KEY': ['Mira', at(-1, 17)],
  'shop-dev GIFT_CARD_SIGNING_KEY': ['Mira', at(-1, 16)],
}

/** A store's own routes. */
const STORE = /\/environments\/([^/]+)\/resources\/([^/]+)\/(.+)$/

export function inside(): Inside {
  const of: Inside = {
    values: {},
    applies: 'after_restart:app',
    activity: [],
    save: 'ok',
    config: { 'cour-prod': configured() },
    machines: built(),
    stores: { 'cour-prod': kept(iso(NOW - 3 * MINUTE)) },
    stored: { files: {}, copies: {} },
    set: { settings: {}, domains: {} },
  }
  let n = 0
  for (const env of [
    'shop-prod',
    'shop-stg',
    'shop-dev',
    'cour-prod',
    'cour-stg',
    'supp-prod',
    'supp-stg',
    'docs-prod',
  ]) {
    of.values[env] = {}
    for (const i of valuesOf(env).items as Json[]) {
      if (i.in_cloud !== 'set') continue
      const name = String(i.name)
      const [by, when] = SET[`${env} ${name}`] ?? ['Leo', at(-40, 9, n++)]
      of.values[env][name] = { type: i.type as Kept['type'], value: String(i.value ?? SECRET), at: when, by }
    }
  }
  return of
}

const wrote = (env: string, name: string, k: Kept): Json => ({
  id: `set-${env}-${name}-${k.at}`,
  at: iso(k.at),
  actor: { type: 'user', id: `user-${k.by.toLowerCase()}`, name: k.by },
  type: `${k.type}.set`,
  environment_id: env,
  summary: `Set the ${k.type} ${name} in ${env.endsWith('prod') ? 'production' : 'staging'}.`,
})

/** A worker whose values can be changed. */
export function giveInside<W extends Pick<Worker, 'more' | 'cloud'>>(w: W, of: Inside = inside()): W {
  const names = (env: string) => valuesOf(env).items as Json[]
  const others = (env: string) =>
    Object.keys(of.values).filter((e) => e !== env && e.split('-')[0] === env.split('-')[0])
  const word = (env: string) => (env.endsWith('prod') ? 'production' : env.endsWith('stg') ? 'staging' : 'dev')
  const set = (env: string, name: string, k: Omit<Kept, 'at' | 'by'>) => {
    of.values[env][name] = { ...k, at: NOW, by: 'Ana' }
  }
  w.more['iii-cloud::values'] ??= (p) => {
    const env = String(p.environment_id)
    const known = names(env).map((i) => {
      const kept = of.values[env][String(i.name)]
      const more: Json = {
        containers: READ[String(i.name)] ?? ['api'],
        in_cloud: kept ? 'set' : 'unset',
        type: kept?.type ?? i.type,
        value: kept?.type === 'variable' ? kept.value : null,
        updated_at: kept ? iso(kept.at) : null,
        suggestions: kept
          ? []
          : others(env)
              .filter((e) => of.values[e][String(i.name)])
              .map((e) => ({ source: 'copy', environment_id: e, environment: word(e), preselect: false })),
      }
      return { ...i, ...more }
    })
    return { ...valuesOf(env, known), save: of.save }
  }
  w.more['iii-cloud::values::save'] ??= (p) => {
    const env = String(p.environment_id)
    const results = (p.items as Json[]).map((i) => {
      const name = String(i.name)
      if (i.from === 'typed') set(env, name, { type: i.type as Kept['type'], value: String(i.value) })
      else {
        const from = of.values[String(i.environment_id)][name]
        set(env, name, { type: from.type, value: from.value })
      }
      return { name, ok: true, error: null }
    })
    return { environment_id: env, results }
  }
  w.more['iii-cloud::secret::generate'] ??= (p) => {
    set(String(p.environment_id), String(p.name), { type: 'secret', value: 'random-and-seen-by-nobody' })
    return { name: p.name, environment_id: p.environment_id }
  }
  const settled = (path: string, method: string, body: Json) => {
    const [, id, what = ''] = /\/environments\/([^/]+)(?:\/(.+))?$/.exec(path) ?? []
    for (const p of w.cloud.projects)
      for (const e of p.envs)
        if (e.id === id) {
          if (what === 'machines/stop') {
            Object.assign(e, { status: 'stopped', health: 'stopped' })
            return { status: 202, body: {} }
          }
          const { production = false, status = 'active', url = `https://${p.name}-${e.name}.acme.example` } = e
          return answerSettings(of.set, { ...e, production, status, url }, method, what, body)
        }
    return undefined
  }
  const api = w.more['iii-cloud::api']
  w.more['iii-cloud::api'] = (p, host) => {
    const [path, q] = [String(p.path), (p.query ?? {}) as Json]
    const refused = Object.keys(w.cloud.refused).some((end) => path.endsWith(end))
    const config = /\/environments\/([^/]+)\/config(\/.*)?$/.exec(path)
    if (config && !refused)
      return of.config[config[1]]
        ? answerConfig(of.config[config[1]], 'GET', config[2] ?? '', q, {})
        : { status: 200, body: { version: 0, draft_changed: false, workers: [], versions: [] } }
    const own = settled(path, 'GET', {})
    if (own && !refused) return own
    const one = STORE.exec(path)
    if (one && !refused) return answerStore(of.stored, of.stores[one[1]] ?? [], 'GET', one[2], one[3], {})
    const inside = /\/environments\/([^/]+)\/(machines|resources)$/.exec(path)
    if (inside && !refused) {
      const [, env, what] = inside
      if (what === 'resources') return { status: 200, body: { resources: of.stores[env] ?? [] } }
      const serves = (w.cloud.deployments[env] ?? []).find((d) => d.current)
      if (of.machines[env])
        return { status: 200, body: machinesOf(of.machines[env], serves ? String(serves.id) : null) }
    }
    const vars = /\/environments\/([^/]+)\/variables$/.exec(path)
    if (vars && !refused) {
      const env = vars[1]
      const all = new Set([...names(env).map((i) => String(i.name)), ...Object.keys(of.values[env])])
      const variables = [...all].map((name) => {
        const kept = of.values[env][name]
        return {
          name,
          type: kept?.type ?? 'secret',
          value: kept?.type === 'variable' ? kept.value : null,
          status: kept ? 'set' : 'missing',
          required_by: READ[name] ?? ['api'],
          applies: of.applies,
          updated_at: kept ? iso(kept.at) : null,
        }
      })
      return { status: 200, body: { variables, planned: true } }
    }
    if (path.endsWith('/activity') && !q.type && of.record && !refused) {
      const project = /projects\/([^/]+)/.exec(path)?.[1] ?? ''
      const mine = w.cloud.projects.find((x) => x.id === project)?.envs.map((e) => e.id) ?? []
      const all = of.record.filter((a) => a.environment_id === null || mine.includes(String(a.environment_id)))
      return { status: 200, body: pageOfActs(all, q.cursor) }
    }
    if (path.endsWith('/activity') && q.type && !refused) {
      const project = /projects\/([^/]+)/.exec(path)?.[1] ?? ''
      const entries = Object.entries(of.values)
        .filter(([env]) => env.startsWith(project.slice(0, 4)))
        .flatMap(([env, all]) => Object.entries(all).map(([name, k]) => wrote(env, name, k)))
        .concat(
          of.activity,
          w.cloud.did.filter((a) => String(a.environment_id).startsWith(project.slice(0, 4))),
          Object.entries(of.config)
            .filter(([env]) => env.startsWith(project.slice(0, 4)))
            .flatMap(([env, c]) =>
              c.versions.map((v) => ({
                id: `config-${env}-${v.number}`,
                at: iso(v.at),
                actor: { type: 'user', id: `user-${v.by.toLowerCase()}`, name: v.by },
                type: 'config.apply',
                environment_id: env,
                summary: `Applied config version ${v.number}.`,
              })),
            ),
        )
        .filter((a) => String(a.type).startsWith(String(q.type)))
        .sort((a, b) => Date.parse(String(b.at)) - Date.parse(String(a.at)))
      return { status: 200, body: { entries, next_cursor: null } }
    }
    return api ? api(p, host) : answer(w.cloud, 'GET', path, q)
  }
  const change = w.more['iii-cloud::api::write']
  w.more['iii-cloud::api::write'] = (p, host) => {
    const [method, path] = [String(p.method), String(p.path)]
    const did = (said: Json): Json => {
      if (Number(said.status) < 300) writeDown(w.cloud, path, method, p.idempotency_key)
      return said
    }
    const refused = Object.keys(w.cloud.refused).some((end) => path.endsWith(end))
    const config = /\/environments\/([^/]+)\/config(\/.*)$/.exec(path)
    if (config && !refused) {
      w.cloud.writes.push({ method, path, key: p.idempotency_key, body: p.body })
      return answerConfig(
        of.config[config[1]],
        method,
        config[2],
        {},
        (p.body ?? {}) as Json,
        whoAsks(p.idempotency_key),
      )
    }
    const own = refused ? undefined : settled(path, method, (p.body ?? {}) as Json)
    if (own) {
      w.cloud.writes.push({ method, path, key: p.idempotency_key, body: p.body })
      return did(own)
    }
    const one = STORE.exec(path)
    if (one && !refused) {
      w.cloud.writes.push({ method, path, key: p.idempotency_key, body: p.body })
      return did(answerStore(of.stored, of.stores[one[1]] ?? [], method, one[2], one[3], (p.body ?? {}) as Json))
    }
    const gone = /\/environments\/([^/]+)\/variables\/([^/]+)$/.exec(path)
    if (gone && method === 'DELETE' && !refused) {
      w.cloud.writes.push({ method, path, key: p.idempotency_key, body: p.query })
      if ((p.query as Json)?.confirm !== gone[2])
        return { status: 422, body: { code: 'CONFIRM_REQUIRED', message: 'Type the name again.' } }
      delete of.values[gone[1]][gone[2]]
      return did({ status: 204, body: null })
    }
    const group = /\/environments\/([^/]+)\/machines\/groups\/([^/]+)$/.exec(path)
    if (group && method === 'PATCH' && !refused && of.machines[group[1]]) {
      w.cloud.writes.push({ method, path, key: p.idempotency_key, body: p.body })
      return did(changeGroup(of.machines[group[1]], group[2], (p.body ?? {}) as Json, p.if_match))
    }
    return change ? change(p, host) : answer(w.cloud, method, path, {}, p.idempotency_key, p.body)
  }
  return w
}
