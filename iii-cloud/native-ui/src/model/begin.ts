/**
 * A project put online from its repository: which ones a team's iii cloud
 * sees, what stands in the way of each, the sentence that says where it goes,
 * and what it is made of, as iii cloud's own plan has it.
 */

import type { SentencePart } from '@iii-dev/native-ui'
import {
  type Deployment,
  each,
  type Json,
  memoryOfSize,
  num,
  obj,
  type Project,
  rows,
  str,
  strs,
  type Vitals,
} from './api'
import type { Rect } from './png'
import { KIND } from './stores'
import { and, bytes, doing, many, plain } from './words'

// ── The repositories ────────────────────────────────────────────────────────

export interface ComposeFile {
  path: string
  workers: readonly string[]
  /** Why it can't be the one; null: it can. */
  why: string | null
  /** The environment its name speaks of. */
  env: string | null
}
export interface Repo {
  id: number
  /** `owner/name`. */
  name: string
  teamId: string
  /** The branch its first environment follows: iii cloud takes no other. */
  branch: string
  files: readonly ComposeFile[]
  /** Nothing was read, which isn't the same as nothing there. */
  unread: boolean
  code: { path: string; runtime: string; server: string | null } | null
}

const PLURAL = 'its name has an s too many: iii cloud reads worker-compose'
function whyNot(m: Json, path: string): string | null {
  const bad = obj(m.invalid)
  if (bad) {
    const line = num(bad.line)
    const at = str(bad.file)
    return `${at && at !== path ? at : 'it'} can’t be read${line ? `, line ${line}` : ''}: ${plain(str(bad.message) ?? 'iii cloud gives no reason')}`
  }
  if (m.choosable === true) return null
  return str(m.issue) === 'PLURAL_FILENAME' ? PLURAL : 'iii cloud can’t take it'
}
export const readRepos = (raw: unknown, teamId: string): Repo[] | null =>
  rows(obj(raw)?.repositories, (r) => {
    const [id, name] = [num(r.id), str(r.full_name)]
    const code = obj(r.code)
    return id !== null && name
      ? {
          id,
          name,
          teamId,
          branch: str(r.default_branch) ?? 'main',
          files: each(r.manifests, (m) => {
            const path = str(m.path)
            return path
              ? { path, workers: strs(m.workers), why: whyNot(m, path), env: str(m.suggested_environment) }
              : null
          }),
          unread: r.unreadable === true,
          code: code
            ? { path: str(code.path) ?? '.', runtime: str(code.runtime) ?? '', server: str(code.web_server) }
            : null,
        }
      : null
  })

export const shortOf = (repo: string): string => repo.split('/').pop() || repo
export const choices = (r: Repo): readonly ComposeFile[] => r.files.filter((f) => !f.why)

const NAMES: Record<string, string> = {
  node: 'Node',
  bun: 'Bun',
  python: 'Python',
  go: 'Go',
  rust: 'Rust',
  express: 'Express',
  fastify: 'Fastify',
  hono: 'Hono',
  koa: 'Koa',
  flask: 'Flask',
  fastapi: 'FastAPI',
  django: 'Django',
}
const spelt = (name: string): string => NAMES[name] ?? name
const a = (word: string): string => (/^[aeiou]/i.test(word) ? `an ${word}` : `a ${word}`)
const inFolder = (path: string): string => (path === '.' ? '' : ` in ${path}/`)

export type Standing =
  | { kind: 'ready' }
  | { kind: 'here'; project: Project }
  /** `ask`: what an agent would be asked to do about it; null: there is nothing to do. */
  | { kind: 'not'; title: string; text: string; ask: string | null }

/** Whether it can go online, and what stands in its way when it can't. */
export function standingOf(r: Repo, projects: readonly Project[]): Standing {
  const project = projects.find((p) => p.teamId === r.teamId && p.repository?.toLowerCase() === r.name.toLowerCase())
  if (project) return { kind: 'here', project }
  if (choices(r).length) return { kind: 'ready' }
  const name = shortOf(r.name)
  if (r.unread)
    return {
      kind: 'not',
      title: 'Its files can’t be read',
      text: `iii cloud read nothing on ${r.branch}: it may be empty, or GitHub doesn’t answer now.`,
      ask: null,
    }
  const pull = 'Then open a pull request, and change nothing else: I read it before it is merged.'
  const [bad] = r.files
  if (bad)
    return {
      kind: 'not',
      title: 'Its compose file has something wrong',
      text: `${bad.path}: ${bad.why}.`.replace(/\.\.$/, '.'),
      ask: `Prepare ${r.name} for iii cloud. Its compose file ${bad.path} can’t be used: ${bad.why}. Put it right, and check it. ${pull}`,
    }
  if (!r.code)
    return { kind: 'not', title: 'Nothing in it runs', text: `iii cloud finds no code to run in ${name}.`, ask: null }
  const { server, runtime } = r.code
  const where = inFolder(r.code.path)
  return {
    kind: 'not',
    title: 'It isn’t ready for iii cloud yet',
    text: server
      ? `${name} is a plain ${spelt(server)} server${where}. iii cloud runs workers, so its routes become functions first. An agent can do that and open a pull request.`
      : `${name} has ${spelt(runtime)} code${where}, and no worker-compose.yaml that says how it runs. An agent can write one and open a pull request.`,
    ask: server
      ? `Prepare ${r.name} for iii cloud. It is ${a(spelt(server))} server${where}: make its routes functions of an iii worker, and write the worker-compose.yaml. Check that it runs here. ${pull}`
      : `Prepare ${r.name} for iii cloud. It has ${spelt(runtime)} code${where} and no worker-compose.yaml: write one, and check that it runs here. ${pull}`,
  }
}
/** What it is, in the line of a list. */
export function repoLine(r: Repo, standing: Standing): string {
  if (standing.kind === 'here') return 'Already here'
  const files = choices(r)
  if (files.length > 1) return `${files.length} compose files`
  if (files.length)
    return `${files[0].path}${files[0].workers.length ? `, ${many(files[0].workers.length, 'worker')}` : ''}`
  if (r.unread) return 'Its files can’t be read'
  if (r.files.length) return `${r.files[0].path} has something wrong`
  if (!r.code) return 'Nothing here runs'
  return r.code.server
    ? `${a(spelt(r.code.server)).replace(/^a/, 'A')} server, no compose file yet`
    : `${spelt(r.code.runtime)} code, no compose file yet`
}
/** The one a person most likely came for: the newest that can go online. Null: none can. */
export const firstReady = (all: readonly Repo[], projects: readonly Project[]): Repo | null =>
  all.find((r) => standingOf(r, projects).kind === 'ready') ?? null

// ── The sentence ────────────────────────────────────────────────────────────

export type Slot = 'repo' | 'file' | 'env'
export const ENVS = ['production', 'staging', 'dev'] as const
/** Why iii cloud wouldn't take the name; null: it does. */
export const envWrong = (name: string): string | null =>
  /^[a-z0-9]+(-[a-z0-9]+)*$/.test(name) && name.length <= 30
    ? null
    : 'Small letters, digits and hyphens, 30 of them at most.'

/** Where it goes, in one sentence. The branch is no choice: the first environment follows the repository's own. */
export function sentenceOf(r: Repo | null, file: ComposeFile | null, env: string, made = false): SentencePart[] {
  const slot = (id: Slot, text: string, label: string): SentencePart => (made ? text : { id, text, label })
  if (!r) return ['Put', slot('repo', '', 'repository'), 'online']
  if (!file) return ['Put', slot('repo', r.name, 'repository'), 'online']
  return [
    'Put',
    slot('repo', r.name, 'repository'),
    `online from ${r.branch}`,
    ...(choices(r).length > 1 ? [', with', slot('file', file.path, 'compose file'), ','] : []),
    'as',
    slot('env', env, 'environment'),
  ]
}

// ── What it is made of ──────────────────────────────────────────────────────

export interface Stem {
  name: string
  /** Its code is in the repository; the others come from the registry. */
  own: boolean
  /** The values it reads and nobody gave yet. */
  waits: readonly string[]
}
/** Workers that share a machine. */
export interface House {
  name: string
  memory: string | null
  stems: readonly Stem[]
}
export interface Made {
  /** `database main`: the same in every reading. */
  id: string
  kind: string
  name: string
  /** The worker it is made for. */
  by: string | null
}
export interface Frame {
  houses: readonly House[]
  stores: readonly Made[]
}

/** Its workers by the machine they share, the repository's own first, and what is made for them. */
export function frameOf(plan: Json, lacks: readonly { name: string; readers: readonly string[] }[]): Frame {
  const kinds = new Map(each(plan.workers, (w) => (str(w.name) ? [String(w.name), str(w.kind)] : null)))
  const stem = (name: string): Stem => ({
    name,
    own: kinds.get(name) === 'path' || kinds.get(name) === 'image',
    waits: lacks.filter((l) => l.readers.includes(name)).map((l) => l.name),
  })
  const houses = each(plan.groups, (g) => {
    const [name, memory] = [str(g.name), memoryOfSize(str(g.size))]
    const stems = strs(g.workers).map(stem)
    return name && stems.length ? { name, memory: memory ? bytes(memory) : null, stems } : null
  })
  const housed = new Set(houses.flatMap((h) => h.stems.map((s) => s.name)))
  const loose = [...kinds.keys()].filter((name) => !housed.has(name))
  const own = (h: House) => (h.stems.some((s) => s.own) ? 0 : 1)
  return {
    houses: [...houses, ...(loose.length ? [{ name: '', memory: null, stems: loose.map(stem) }] : [])].sort(
      (x, y) => own(x) - own(y),
    ),
    stores: each(plan.resources, (r) => {
      const [kind, name] = [str(r.kind), str(r.alias)]
      if (!kind || !name || r.mode === 'external' || r.action === 'unused') return null
      return {
        id: `${kind} ${name}`,
        kind: KIND[kind as keyof typeof KIND] ?? kind,
        name,
        by: str(r.via) === 'ui' ? null : str(r.via),
      }
    }),
  }
}
/** Before anything is made only the names are known. */
export const frameOfFile = (f: ComposeFile): Frame => ({
  houses: f.workers.length
    ? [{ name: '', memory: null, stems: f.workers.map((name) => ({ name, own: true, waits: [] })) }]
    : [],
  stores: [],
})
export const houseLine = (h: House): string => [h.name, h.memory].filter((x) => x).join(', ')
export const stemsOf = (f: Frame): Stem[] => f.houses.flatMap((h) => h.stems)

/** Which of its parts are there already, while its first version goes up: a store by its stage, a worker by its own word. */
export function upNow(f: Frame, d: Deployment | null, vitals: Vitals | null): ReadonlySet<string> {
  const done = (stage: string) =>
    d?.status === 'ready' || ['passed', 'skipped'].includes(d?.stages.find((s) => s.name === stage)?.status ?? '')
  return new Set([
    ...(done('resources') ? f.stores.map((s) => s.id) : []),
    ...stemsOf(f)
      .filter((s) => done('workers') || vitals?.workers.some((w) => w.worker === s.name && w.ready))
      .map((s) => s.name),
  ])
}
/** What a screen reader hears in place of the picture. */
export function heard(f: Frame, up: ReadonlySet<string>): string {
  const stems = stemsOf(f)
  const own = stems.filter((s) => s.own).map((s) => s.name)
  const waits = stems.filter((s) => s.waits.length).map((s) => s.name)
  const there = stems.filter((s) => up.has(s.name)).length
  return [
    `${many(stems.length, 'worker')}${own.length && own.length < stems.length ? `, ${and(own)} from the repository` : ''}`,
    ...(f.stores.length ? [and(f.stores.map((s) => `${s.kind} ${s.name}`))] : []),
    ...(waits.length ? [`${and(waits)} ${waits.length > 1 ? 'wait' : 'waits'} for a value`] : []),
    ...(there ? [`${there} of ${stems.length} started`] : []),
  ].join('. ')
}

// ── Going online ────────────────────────────────────────────────────────────

export const toGo = (n: number): string => `${many(n, 'value')} to go`
/** What its first version does now, as a title. */
export const goingWords = (d: Deployment): string => {
  const words = doing(d)
  return words === 'on its way' || words === 'waiting its turn' ? 'It is on its way' : `It is ${words}`
}

// ── The "i" of a worker, bigger ─────────────────────────────────────────────

/** What is solid is letters of the code face at this size: what isn't there yet is a picture as wide and as tall as their ink, with what a line leaves under it. */
export const STEM = { font: 30, w: 18, dot: 15, gap: 4, body: 40, own: 84, under: 2 } as const
export function stemOf(own: boolean) {
  const { w, dot, gap } = STEM
  const body = own ? STEM.own : STEM.body
  return { w, dot, gap, body, h: dot + gap + body + STEM.under }
}
/** The edge of one that isn't there yet. */
export function stemEdge(own: boolean): Rect[] {
  const { w, dot, gap, body } = stemOf(own)
  return [
    { x: 0, y: 0, w, h: dot, edge: 1.5 },
    { x: 0, y: dot + gap, w, h: body, edge: 1.5 },
  ]
}

// ── Signing in ──────────────────────────────────────────────────────────────

/** The letters without what stands between them, in rows of the same length. */
/** How big they stand: across the page where they are big enough so, else four in a row. 120 is as big as a letter goes, and a low page takes less. */
export function codeSize(count: number, width: number, most = 120): { across: number; cell: number; size: number } {
  const at = (across: number) => {
    const cell = Math.floor((width - (across - 1) * LETTER_GAP) / across)
    return { across, cell: Math.min(cell, 100), size: Math.min(most, Math.floor(cell / 0.66)) }
  }
  const row = at(Math.max(1, count))
  return row.size >= Math.min(96, most) ? row : at(Math.min(4, Math.max(1, count)))
}
export const LETTER_GAP = 14
export const rowsOf = (code: string, across: number): string[][] => {
  const letters = [...code.replace(/[^\p{L}\p{N}]/gu, '')]
  return Array.from({ length: Math.ceil(letters.length / across) }, (_, i) =>
    letters.slice(i * across, (i + 1) * across),
  )
}
