/** Lists as the host draws them: every string worked out here, since a template formats nothing. */

import type { KnownIcon } from '@iii-dev/native-ui'
import type { Family, Group, Scope } from './families'
import type { Feed, FeedRow } from './feed'
import { changedPaths } from './feed'
import { clip, count, plural } from './format'
import type { Json } from './json'
import type { Neighbours } from './kinds'
import { type Entry, preview } from './shape'

const MAX_NAME = 300

// ── Scopes ──────────────────────────────────────────────────────────────────

export interface ScopeRow {
  key: string
  /** The scope it opens; null for a family, which opens its members. */
  scope: string | null
  title: string
  subtitle: string
  /** The same, short, for a narrow column. */
  count: string
  depth: number
  family: boolean
  expanded: boolean
  picked: boolean
  /** The last change seen, and the last minute by five seconds: nothing before one is seen. */
  at: number | null
  bars: number[][]
  live: { at: number; every: number } | null
  active: boolean
}

/** The most active first, as far as was seen; the rest stay in the worker's order, by name. */
export function byActivity(groups: readonly Group[], feed: Feed): readonly Group[] {
  const seen = new Map(feed.scopes().map((name) => [name, feed.changesOf(name)]))
  if (!seen.size) return groups
  const active: { group: Group; changes: number }[] = []
  const rest: Group[] = []
  for (const group of groups) {
    let changes = 0
    if (group.kind === 'scope') changes = seen.get(group.name) ?? 0
    else for (const member of group.members) changes += seen.get(member.name) ?? 0
    if (changes) active.push({ group, changes })
    else rest.push(group)
  }
  active.sort((a, b) => b.changes - a.changes)
  return [...active.map((one) => one.group), ...rest]
}

/** The first `most` rows: the list asks for more as the person reaches its end. */
export function scopeRows(
  groups: readonly Group[],
  feed: Feed,
  expanded: ReadonlySet<string>,
  picked: string | null,
  most = Number.POSITIVE_INFINITY,
): ScopeRow[] {
  const single = (scope: Scope, id: string, depth: number): ScopeRow => {
    const pulse = feed.pulse(scope.name)
    return {
      key: id,
      scope: scope.name,
      title: clip(scope.name, MAX_NAME) || '(no name)',
      subtitle: plural(scope.keys, 'key'),
      count: count(scope.keys),
      depth,
      family: false,
      expanded: false,
      picked: scope.name === picked,
      at: feed.lastOf(scope.name),
      bars: [pulse?.bars ?? []],
      live: pulse && { at: pulse.at, every: pulse.every },
      active: pulse !== null,
    }
  }
  const family = (group: Family): ScopeRow => {
    const lasts = group.members.flatMap((member) => feed.lastOf(member.name) ?? [])
    const open = expanded.has(group.id)
    return {
      key: group.id,
      scope: null,
      title: clip(group.label, MAX_NAME),
      subtitle: `${count(group.members.length)} scopes, ${plural(group.keys, 'key')}`,
      count: `${count(group.members.length)} scopes`,
      depth: 0,
      family: true,
      expanded: open,
      picked: !open && group.members.some((member) => member.name === picked),
      at: lasts.length ? Math.max(...lasts) : null,
      bars: [],
      live: null,
      active: false,
    }
  }
  const out: ScopeRow[] = []
  for (const group of groups) {
    if (out.length >= most) break
    if (group.kind === 'scope') {
      out.push(single(group, group.id, 0))
      continue
    }
    const row = family(group)
    out.push(row)
    if (!row.expanded) continue
    for (const member of group.members) {
      if (out.length >= most) break
      out.push(single(member, `${group.id} ${member.name}`, 1))
    }
  }
  return out
}

// ── Keys ────────────────────────────────────────────────────────────────────

export interface KeyRow {
  key: string
  title: string
  preview: string
  at: number | null
  picked: boolean
}

export const keyRows = (
  entries: readonly Entry[],
  at: (key: string) => number | null,
  picked: string | null,
  neighbours?: Neighbours,
): KeyRow[] =>
  entries.map((entry) => ({
    key: entry.key,
    title: clip(entry.key, MAX_NAME) || '(no name)',
    preview: preview(entry, neighbours),
    at: at(entry.key),
    picked: entry.key === picked,
  }))

// ── The feed ────────────────────────────────────────────────────────────────

const LOOKS: Record<FeedRow['type'], { icon: KnownIcon; hue: 'none' | 'green' | 'rose'; said: string }> = {
  updated: { icon: 'arrow-right', hue: 'none', said: 'updated' },
  created: { icon: 'plus', hue: 'green', said: 'created' },
  deleted: { icon: 'x', hue: 'rose', said: 'deleted' },
}

export interface ChangeRow {
  key: string
  /** 0: a change; 1: a stretch nobody watched. */
  kind: 0 | 1
  /** `orders / 4821, updated`: what a screen reader says of it. */
  title: string
  /** `orders /`, muted before the key. */
  where: string
  icon: string
  hue: string
  said: string
  before?: Json
  after?: Json
  more: string
  hasMore: boolean
  writer: string
  hasWriter: boolean
  at: number | null
  scope: string
  name: string
  /** The key as the row shows it. */
  shown: string
}

/** `4 min`, `2 h`: how long nobody watched. */
export function lasted(ms: number): string {
  const seconds = Math.max(1, Math.round(ms / 1000))
  if (seconds < 60) return `${seconds} s`
  const minutes = Math.round(seconds / 60)
  return minutes < 60 ? `${minutes} min` : `${Math.round(minutes / 60)} h`
}

/** What the change on screen leaves out. */
function moreOf(row: FeedRow): string {
  const { before, after, more, cut } = row.change
  if (cut) return before === undefined && after === undefined ? 'Too large to compare here' : 'More may have changed'
  return more ? `${plural(more, 'other field')} changed` : ''
}

/** `room`: how much of a scope's name the row has room for before its key. */
export function changeRows(rows: readonly FeedRow[], feed: Feed, room = 24): ChangeRow[] {
  const out: ChangeRow[] = []
  rows.forEach((row, i) => {
    const look = LOOKS[row.type]
    const { before, after } = row.change
    const more = moreOf(row)
    out.push({
      key: `${row.id}`,
      kind: 0,
      title: `${clip(row.scope, 80)} / ${clip(row.key, 120)}, ${look.said}`,
      where: `${clip(row.scope, room) || '(no name)'} /`,
      icon: look.icon,
      hue: look.hue,
      said: look.said,
      // Absent, not undefined: the host tells "nothing there" from a null.
      ...(before === undefined ? {} : { before }),
      ...(after === undefined ? {} : { after }),
      more,
      hasMore: more !== '',
      writer: row.writer ?? '',
      hasWriter: row.writer !== null,
      at: row.at,
      scope: row.scope,
      name: row.key,
      shown: clip(row.key, MAX_NAME) || '(no name)',
    })
    const older = rows[i + 1]
    const away = older ? feed.awayBetween(row, older) : 0
    if (away) {
      out.push({
        key: `away ${row.id}`,
        kind: 1,
        title: `Nobody was watching for ${lasted(away)}`,
        where: '',
        icon: 'minus',
        hue: 'none',
        said: '',
        more: '',
        hasMore: false,
        writer: '',
        hasWriter: false,
        at: null,
        scope: '',
        name: '',
        shown: '',
      })
    }
  })
  return out
}

/** One seen write of a key in words: `status, total`, `Created`. */
export function writeLine(row: FeedRow): string {
  if (row.type === 'created') return 'Created'
  if (row.type === 'deleted') return 'Deleted'
  const { before, after, more, cut } = row.change
  const { paths } = changedPaths(before, after)
  if (!paths.length && cut) return 'Too large to compare here'
  if (!paths.length) return 'Written with the same value'
  const names = [...new Set(paths.map((path) => String(path[0] ?? 'the value')))]
  return `${names.join(', ')}${cut ? ' and maybe more' : more ? ` and ${count(more)} more` : ''}`
}
