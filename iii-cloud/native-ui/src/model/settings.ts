/** How an environment is built, checked and opened, as sentences whose words are changed one at a time; and its addresses. */

import type { JsonObject, SentencePart, StepItem } from '@iii-dev/native-ui'
import { among, each, obj, str, strs } from './api'
import { and, many } from './words'

const TRIGGERS = ['push', 'ci', 'prebuilt'] as const
const ACCESS = ['public', 'team'] as const
export interface Settings {
  name: string
  branch: string | null
  trigger: (typeof TRIGGERS)[number]
  manifest: string | null
  root: string | null
  status: 'active' | 'stopped' | 'deleting'
  host: string | null
  build: string | null
  release: { worker: string; command: string; timeout: string | null } | null
  health: { path: string; timeout: string | null } | null
  /** Sent back whole: iii cloud keeps nothing of it that isn't sent. */
  web: JsonObject | null
  /** Who can open it: from the next deploy on, else now. */
  access: (typeof ACCESS)[number] | null
  /** What waits for the next deploy, by iii cloud's names. */
  pending: readonly string[]
  /** What the compose file sets, by the same. */
  fromFile: readonly string[]
}
export const hostOf = (url: string | null): string | null =>
  url?.replace(/^https?:\/\//, '').replace(/\/.*$/, '') || null

export function readSettings(raw: unknown): Settings | null {
  const o = obj(raw)
  const [name, trigger] = [str(o?.name), among(o?.deploy_trigger, TRIGGERS)]
  const status = among(o?.status, ['active', 'stopped', 'deleting'] as const)
  if (!o || !name || !trigger || !status) return null
  const s = obj(o.settings)
  const [release, health, web] = [obj(s?.release), obj(s?.healthcheck), obj(s?.web)]
  const [worker, command, path] = [str(release?.worker), str(release?.command), str(health?.path)]
  return {
    name,
    branch: str(o.branch),
    trigger,
    manifest: str(o.manifest),
    root: str(s?.root_directory),
    status,
    host: hostOf(str(o.url)),
    build: str(s?.build_command),
    release: worker && command ? { worker, command, timeout: str(release?.timeout) } : null,
    health: path ? { path, timeout: str(health?.timeout) } : null,
    web: web as JsonObject | null,
    access: among(web?.access, ACCESS) ?? among(obj(o.web_access)?.access, ACCESS),
    pending: strs(o.pending),
    fromFile: strs(o.from_file),
  }
}

// ── The sentences ───────────────────────────────────────────────────────────

export type Word =
  | 'trigger'
  | 'branch'
  | 'manifest'
  | 'build'
  | 'release'
  | 'worker'
  | 'path'
  | 'timeout'
  | 'access'
  | 'power'
  | 'name'

/** What a word is worth now; null: nothing. */
export const worthOf = (s: Settings, word: Word): string | null =>
  ({
    trigger: s.trigger,
    branch: s.branch,
    manifest: s.manifest,
    build: s.build,
    release: s.release?.command ?? null,
    worker: s.release?.worker ?? null,
    path: s.health?.path ?? null,
    timeout: s.health?.timeout ?? null,
    access: s.access,
    power: s.status,
    name: s.name,
  })[word]

export const TRIGGER = { push: 'Every push', ci: 'Your own CI', prebuilt: 'Your own CI' } as const
export const WHO = { public: 'Anyone', team: 'Only the team' } as const
/** `30 s`, `5 min`. */
export const timeText = (t: string): string => t.replace(/s$/, ' s').replace(/m$/, ' min')

/** Whether two say the same: iii cloud may write `60s` as `1m`. */
export function isSameWorth(word: Word, a: string | null, b: string | null): boolean {
  const seconds = (t: string) => Number.parseInt(t, 10) * (t.endsWith('m') ? 60 : 1)
  return a === b || (word === 'timeout' && !!a && !!b && seconds(a) === seconds(b))
}
const worthText = (s: Settings, word: Word): string | null => {
  const w = worthOf(s, word)
  const said = word === 'trigger' ? TRIGGER[s.trigger] : s.access && word === 'access' ? WHO[s.access] : null
  return w && (said?.toLowerCase() ?? (word === 'timeout' ? timeText(w) : w))
}
/** What it was before it was changed, to be put back. */
export const wasText = (s: Settings, word: Word): string => {
  const w = worthText(s, word)
  return w === null ? 'There was none.' : `It was ${w}.`
}
/** What it is, at the end of a sentence. */
export const isText = (s: Settings, word: Word): string => {
  const w = worthText(s, word)
  return w === null ? 'there is none now' : `it is ${w} now`
}

export function sentencesOf(s: Settings): SentencePart[][] {
  const word = (id: Word, text: string, label: string): SentencePart => ({ id, text, label })
  const file = s.manifest ? [word('manifest', s.manifest, 'the compose file')] : ['what it is sent']
  const deploys: SentencePart[] = [
    word('trigger', TRIGGER[s.trigger], 'what deploys it'),
    ...(s.trigger === 'push' && s.branch ? ['to', word('branch', s.branch, 'its branch')] : []),
    s.trigger === 'prebuilt' ? 'builds and sends' : 'deploys',
    ...file,
    ...(s.root ? [`of ${s.root}`] : []),
    ...(s.trigger === 'prebuilt'
      ? []
      : [s.build ? ', built with' : ', built', word('build', s.build ?? 'as each worker says', 'how it is built')]),
    '.',
    ...(s.release
      ? [
          word('worker', s.release.worker, 'who runs it'),
          'runs',
          word('release', s.release.command, 'what runs first'),
          'first.',
        ]
      : [word('release', 'Nothing', 'what runs first'), 'runs before it.']),
    ...(s.health
      ? [
          'It is live when',
          word('path', s.health.path, 'the address asked'),
          'answers within',
          word('timeout', s.health.timeout ? timeText(s.health.timeout) : 'its usual time', 'how long it may take'),
          '.',
        ]
      : [word('path', 'No address', 'the address asked'), 'is asked before it is live.']),
  ]
  const opens: SentencePart[] =
    s.access && s.host
      ? [s.web ? word('access', WHO[s.access], 'who can open it') : WHO[s.access], 'can open', `${s.host}.`]
      : []
  return [
    deploys,
    [
      ...opens,
      'It is',
      s.status === 'deleting'
        ? 'being removed'
        : word('power', s.status === 'active' ? 'on' : 'stopped', 'whether it runs'),
      ', and is called',
      word('name', s.name, 'its name'),
      '.',
    ],
  ]
}

/** What is asked of iii cloud for another worth of a word; null: nothing of it any more. */
export function bodyOf(s: Settings, word: Word, to: string | null, workers: readonly string[] = []): JsonObject {
  const of = (settings: JsonObject): JsonObject => ({ settings })
  const timed = (t: string | null | undefined): JsonObject => (t ? { timeout: t } : {})
  switch (word) {
    case 'trigger':
      return { deploy_trigger: to }
    case 'build':
      return of({ build_command: to })
    case 'worker':
    case 'release': {
      const command = word === 'release' ? to : (s.release?.command ?? null)
      const worker = (word === 'worker' ? to : s.release?.worker) ?? workers[0] ?? ''
      return of({ release: command ? { worker, command, ...timed(s.release?.timeout) } : null })
    }
    case 'path':
      return of({ healthcheck: to ? { path: to, ...timed(s.health?.timeout) } : null })
    case 'timeout':
      return of({ healthcheck: { path: s.health?.path ?? '/', ...timed(to) } })
    case 'access':
      return of({ web: { ...s.web, access: to } })
    default:
      return { [word]: to }
  }
}

/** As iii cloud writes it; null: nothing. */
export function written(word: Word, typed: string): string | null {
  const t = typed.trim()
  if (word === 'timeout')
    return /^\d+$/.test(t) ? `${t}s` : t.replace(/\s*(s|m)(in|ec)?\.?$/i, (_, u) => u.toLowerCase())
  return t || null
}
/** Why it can't be that; null: it can. */
export function wrongWith(word: Word, to: string | null): string | null {
  if (word === 'timeout') return /^[1-9]\d*(s|m)$/.test(to ?? '') ? null : 'Seconds or minutes, as 30 s or 2 min.'
  if (word === 'path') return !to || /^\/\S*$/.test(to) ? null : 'It starts with / and has no space.'
  if (word === 'branch') return to && !/[\s*?[\]~^:\\]/.test(to) ? null : 'One branch, by its whole name.'
  if (word === 'name')
    return to && to.length <= 30 && /^[a-z0-9]+(-[a-z0-9]+)*$/.test(to)
      ? null
      : 'Small letters, digits and -, at most 30.'
  if (word === 'manifest') return to && !/\s/.test(to) ? null : 'The file, by its place in the repository.'
  return to?.includes('\n') ? 'One line.' : null
}

const WAITS: Record<string, string> = {
  build: 'how it is built',
  build_command: 'how it is built',
  release: 'what runs first',
  healthcheck: 'when it is live',
  web: 'who can open it',
  groups: 'its machines',
  branch: 'its branch',
  manifest: 'its compose file',
  runtimes: 'its runtimes',
  root_directory: 'its directory',
}
/** `2 changes, saved: how it is built and its machines`. */
export const waitingText = (s: Settings): string =>
  `${many(s.pending.length, 'change')}, saved: ${and([...new Set(s.pending.map((p) => WAITS[p] ?? p.replace(/_/g, ' ')))])}`
const IN_FILE: Partial<Record<Word, string>> = {
  build: 'build',
  release: 'release',
  worker: 'release',
  path: 'healthcheck',
  timeout: 'healthcheck',
  access: 'web',
}
/** Whether the compose file says it too: then the next deploy waits for somebody to choose. */
export const inFile = (s: Settings, word: Word): boolean => s.fromFile.includes(IN_FILE[word] ?? '')

// ── Its addresses ───────────────────────────────────────────────────────────

export interface Domain {
  id: string
  host: string
  status: 'pending_dns' | 'verifying' | 'active' | 'failed'
  proof: { name: string; value: string } | null
}
export const readDomain = (raw: unknown): Domain | null => {
  const o = obj(raw)
  const [id, host, v] = [str(o?.id), str(o?.hostname), obj(o?.verification)]
  const status = among(o?.status, ['pending_dns', 'verifying', 'active', 'failed'] as const)
  const [name, value] = [str(v?.name), str(v?.value)]
  return id && host && status ? { id, host, status, proof: name && value ? { name, value } : null } : null
}
export const readDomains = (raw: unknown): Domain[] | null =>
  Array.isArray(obj(raw)?.domains) ? each(obj(raw)?.domains, readDomain) : null

/** What follows when it is taken away, before a person does it. */
export const awayDomain = (d: Domain, own: string | null): string =>
  `${
    d.status === 'active'
      ? `It leaves this list at once, and within a minute it brings nobody here any more. ${own ?? 'Its own address'} goes on working.`
      : 'It isn’t open yet: nobody loses their way.'
  } Its records stay where its DNS is kept: take them out there too. To have it back, it is added and checked again.`
export const DOMAIN: Record<Domain['status'], readonly [title: string, text: string]> = {
  pending_dns: [
    'Its records aren’t there yet',
    'Add both where its DNS is kept. After that it can take a while until they are seen.',
  ],
  verifying: ['Its certificate is being made', 'The records are there. It usually takes a few minutes.'],
  failed: ['Its certificate couldn’t be made', 'Each check tries it once more.'],
  active: ['It opens', ''],
}
/** What is written in the DNS: the proof that it is theirs, and where it goes. */
export const recordsOf = (d: Domain, own: string | null) => [
  ...(d.proof ? [{ type: 'TXT', ...d.proof }] : []),
  ...(own && own !== d.host ? [{ type: 'CNAME', name: d.host, value: own }] : []),
]
/** The same for whoever keeps the DNS. */
export const lettersOf = (d: Domain, own: string | null): string =>
  [
    `Please add these records to the DNS of ${d.host}:`,
    ...recordsOf(d, own).map((r) => `${r.type}\nName: ${r.name}\nValue: ${r.value}`),
  ].join('\n\n')
/** A host as it was typed or pasted; null: it is none. */
export const typedHost = (typed: string): string | null => {
  const host = hostOf(typed.trim().toLowerCase())
  return host && /^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}$/.test(host) ? host : null
}

// ── What a version that waits brings ────────────────────────────────────────

/** Of what iii cloud would do with it (`/plan`): what a person has to know before it goes on. */
export interface Plan {
  release: { worker: string; command: string } | null
  /** Against what serves: null where nothing does. */
  workers: { added: string[]; changed: string[]; removed: string[] } | null
  /** Databases and the like that are made for it. */
  makes: string[]
}
export function readPlan(raw: unknown): Plan | null {
  const plan = obj(obj(raw)?.plan)
  if (!plan) return null
  const release = obj(obj(plan.settings)?.release)
  const [worker, command, changes] = [str(release?.worker), str(release?.command), obj(plan.changes)]
  const workers = obj(changes?.workers)
  return {
    release: worker && command ? { worker, command } : null,
    workers:
      changes?.baseline === true && workers
        ? {
            added: strs(workers.added),
            changed: each(workers.changed, (w) => str(obj(w)?.name)),
            removed: strs(workers.removed),
          }
        : null,
    makes: strs(obj(changes?.resources)?.added).map((r) => {
      const [kind, name] = r.split('/')
      return name ? `the ${kind === 'storage' ? 'bucket' : kind} ${name}` : r
    }),
  }
}
/** The steps it takes once it has what it waits for. */
export function bringsOf(plan: Plan | null, serves: number | null, host: string | null): StepItem[] {
  const { release, workers: w, makes = [] } = plan ?? {}
  const goesOn = serves === null ? '' : `If it fails, #${serves} goes on.`
  const verb = (all: string[], one: string, more: string) =>
    all.length ? [`${and(all)} ${all.length > 1 ? more : one}`] : []
  const news = w
    ? [
        ...verb(w.added, 'is new', 'are new'),
        ...verb(w.changed, 'changes', 'change'),
        ...verb(w.removed, 'goes away', 'go away'),
      ]
    : []
  return [
    ...(makes.length
      ? [
          {
            title: `${and(makes)} ${makes.length > 1 ? 'are' : 'is'} made`.replace(/^t/, 'T'),
            detail: 'It is there from then on.',
          },
        ]
      : []),
    ...(release
      ? [{ title: `${release.command} runs first`, detail: `${release.worker} runs it. ${goesOn}`.trim() }]
      : []),
    ...(news.length ? [{ title: news.join(', ') }] : []),
    {
      title: host ? `It serves ${host}` : 'It serves',
      detail: serves === null ? 'Nothing does so far.' : `#${serves} does until then, and is kept.`,
    },
  ]
}
