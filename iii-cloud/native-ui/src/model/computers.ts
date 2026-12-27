/** The team's computers in iii cloud: what each is, whether it is on, and what a new one may be. */

import { each, num, obj, str, time } from './api'
import { and, many, OWNER_ASKED, Refusal, why } from './words'

export type Power = 'on' | 'coming' | 'going' | 'off' | 'failed'
const POWER: Record<string, Power> = {
  creating: 'coming',
  starting: 'coming',
  running: 'on',
  stopping: 'going',
  stopped: 'off',
  failed: 'failed',
}
/** What one that is coming up waits for, in the order they come. */
export const STEPS = ['machine', 'computer', 'engine', 'address'] as const
export const STEP: Record<(typeof STEPS)[number], string> = {
  machine: 'A machine for it',
  computer: 'Its disk',
  engine: 'iii on it',
  address: 'Its address',
}

export interface Computer {
  id: string
  name: string
  size: string
  /** GiB. */
  memory: number
  cpu: number | null
  disk: number
  power: Power
  /** Made just now: it was never on. */
  fresh: boolean
  /** Which of the steps it is at; null: iii cloud doesn't know. */
  step: number | null
  failure: string | null
  /** Who made it; null: that account is gone. */
  by: string | null
  /** The same, as iii cloud's record names them. */
  person: string | null
  /** For everybody in the team, or for who made it alone. */
  shared: boolean
  since: number | null
  /** This person's: to go in, and to turn it on and off. */
  opens: boolean
  turns: boolean
  /** What to type to go in; null: this iii cloud has no such door. */
  ssh: string | null
}
export interface Computers {
  all: readonly Computer[]
  /** The most the team may have; null: nobody says. */
  most: number | null
}

const reasonOf = (raw: unknown): string | null => {
  const e = obj(raw)
  return e ? why(new Refusal(str(e.code) ?? '', str(e.message) ?? '')) : null
}
export function readComputers(raw: unknown): Computers | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.computers)) return null
  const all = each(o.computers, (c): Computer | null => {
    const [id, name, power] = [str(c.id), str(c.name), POWER[str(c.state) ?? '']]
    if (!id || !name || !power) return null
    const [can, ssh] = [obj(c.can), obj(c.ssh)]
    const step = STEPS.indexOf(str(c.step) as (typeof STEPS)[number])
    return {
      id,
      name,
      size: str(c.size) ?? '',
      memory: num(c.memory_gib) ?? 0,
      cpu: num(c.cpu),
      disk: num(c.disk_gib) ?? 0,
      power,
      fresh: c.state === 'creating',
      step: power === 'coming' && step >= 0 ? step : null,
      failure: power === 'failed' ? reasonOf(c.failure) : null,
      by: str(obj(c.created_by)?.name)?.replace(/@.*$/, '') || null,
      person: str(obj(c.created_by)?.id),
      shared: c.access === 'team',
      since: power === 'on' ? time(c.started_at) : null,
      opens: can?.open === true,
      turns: can?.operate === true,
      ssh: str(ssh?.command),
    }
  })
  return { all, most: num(o.computer_limit) }
}

/** The ones on before the others at first; then each stays where it is, whatever it does, and a new one comes first. */
export function placed(had: readonly string[], all: readonly Computer[]): string[] {
  const known = new Set(had)
  const here = new Set(all.map((c) => c.id))
  const fresh = all.filter((c) => !known.has(c.id))
  const last = (c: Computer) => Number(c.power === 'off')
  return [...fresh.sort((a, b) => last(a) - last(b)).map((c) => c.id), ...had.filter((id) => here.has(id))]
}

/** `1 on, 1 off`. */
export function countText(all: readonly Computer[]): string {
  const n = (of: Power[]) => all.filter((c) => of.includes(c.power)).length
  const parts = [
    [n(['on']), 'on'],
    [n(['coming']), 'starting'],
    [n(['going']), 'turning off'],
    [n(['off']), 'off'],
    [n(['failed']), 'didn’t start'],
  ] as const
  return parts.flatMap(([k, word]) => (k ? [`${k} ${word}`] : [])).join(', ') || 'none'
}
/** `medium` as iii cloud shows it, or with a capital where its list wasn't read. */
export const sizeName = (size: string, sizes: Sizes | null | undefined): string =>
  sizes?.all.find((s) => s.size === size)?.name ?? size.replace(/^[a-z]/, (x) => x.toUpperCase())
/** `Medium, 4 GiB, 40 GiB of disk`. */
export const aboutText = (c: Computer, sizes: Sizes | null | undefined): string =>
  [sizeName(c.size, sizes), c.memory ? `${c.memory} GiB` : '', c.disk ? `${c.disk} GiB of disk` : '']
    .filter((x) => x)
    .join(', ')
/** Whose it is and who goes in, in a sentence. */
export function whoseText(c: Computer): string {
  if (c.shared) return `${c.by ? `${c.by} made it. ` : ''}The whole team goes in.`
  if (c.opens) return 'Only you go in.'
  return c.by ? `${c.by}’s: only ${c.by} goes in.` : 'Nobody goes in: whoever made it is gone.'
}

// ── How it is drawn ─────────────────────────────────────────────────────────

/** How tall it stands: the same step each time the memory doubles. */
export const tallOf = (memory: number): number =>
  56 + 16 * Math.min(4, Math.max(0, Math.round(Math.log2(Math.max(1, memory))) - 1))

// ── A new one ───────────────────────────────────────────────────────────────

export interface Size {
  size: string
  name: string
  memory: number
  cpu: number | null
  /** On a machine that is only its own, which has to come first. */
  own: boolean
  /** Why it can't be had now; null: it can. */
  no: string | null
}
export interface Sizes {
  first: string
  all: readonly Size[]
  disk: { min: number; max: number; first: number }
}
export function readSizes(raw: unknown): Sizes | null {
  const o = obj(raw)
  const disk = obj(o?.disk)
  const all = each(o?.sizes, (s): Size | null => {
    const size = str(s.size)
    return size
      ? {
          size,
          name: str(s.name) ?? size,
          memory: num(s.memory_gib) ?? 0,
          cpu: num(s.cpu),
          own: s.dedicated === true,
          no: s.available === false ? (reasonOf(s.unavailable) ?? 'It can’t be had now') : null,
        }
      : null
  })
  if (!all.length) return null
  return {
    first: str(o?.default_size) ?? all[0].size,
    all,
    disk: { min: num(disk?.min_gib) ?? 10, max: num(disk?.max_gib) ?? 500, first: num(disk?.default_gib) ?? 20 },
  }
}

/** Why it can't be called so; null: it can. */
export function nameProblem(name: string, taken: readonly Computer[], team: string): string | null {
  if (!name) return null
  if (name.length > 32) return `${many(name.length - 32, 'letter')} too long.`
  if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(name)) return 'Small letters and numbers, with single hyphens between them.'
  return taken.some((c) => c.name === name) ? `${team} has one with this name.` : null
}
/** What a person types becomes a name as they go: spaces are hyphens, and capitals small. */
export const nameOf = (typed: string): string =>
  typed
    .toLowerCase()
    .replace(/[\s_]+/g, '-')
    .replace(/^-/, '')

/** Why the team can't have one more; null: it can, or nobody knows. */
export function fullText(c: Computers, team: string): string | null {
  if (c.most === null || c.all.length < c.most) return null
  return c.most === 0
    ? `${team} has no computers in iii cloud. ${OWNER_ASKED}.`
    : `${team} has ${c.most === 1 ? 'the one computer' : `all ${c.most} computers`} it may have. ${OWNER_ASKED}.`
}
/** Why none of the sizes can be had: they all say the same, or say it apart. */
export function noneText(sizes: Sizes): string | null {
  if (sizes.disk.max < sizes.disk.min) return `There is no room for the disk of another one. ${OWNER_ASKED}.`
  if (sizes.all.some((s) => !s.no)) return null
  return `${and([...new Set(sizes.all.map((s) => s.no as string))])}.`
}
/** The size it begins with: iii cloud's, or the smallest that can be had. */
export const firstOf = (sizes: Sizes): string | null =>
  (sizes.all.find((s) => s.size === sizes.first && !s.no) ?? sizes.all.find((s) => !s.no))?.size ?? null

/** Whether it is as it was on the screen: on since the same time, or off still. */
export const isSame = (seen: Computer, now: Computer | undefined): boolean =>
  !!now && now.power === seen.power && now.since === seen.since
