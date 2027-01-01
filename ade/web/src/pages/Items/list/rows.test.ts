import { describe, expect, it } from 'vitest'
import type { WorkerSource } from '../api/queries'
import type { ItemRow } from '../types'
import { rowStatus } from './row-status'
import {
  FOUND_ELSEWHERE,
  findRow,
  groupRows,
  matchScore,
  narrowRows,
  sortRows,
} from './rows'

const row = (key: string, more: Partial<ItemRow> = {}): ItemRow => ({
  worker: 'harbor',
  id: `pull_request:git.example.com/quay/tide#${key}`,
  kind: 'pull_request',
  provider: 'made-up',
  host: 'git.example.com',
  scope: 'quay/tide',
  key,
  label: `#${key}`,
  url: `https://git.example.com/quay/tide/pull/${key}`,
  title: `Change ${key}`,
  state: { category: 'open' },
  created_at: '2026-12-01T10:00:00Z',
  updated_at: `2026-12-0${key[0]}T10:00:00Z`,
  account: 'mira',
  ...more,
})
const person = (id: string) => ({ id, name: id })
const passed = { total: 2, passed: 2, failed: 0, running: 0 }
const failed = { total: 2, passed: 1, failed: 1, running: 0 }
const running = { total: 2, passed: 1, failed: 0, running: 1 }
const keys = (rows: ItemRow[]) => rows.map(({ key }) => key)

describe('groups', () => {
  const rows = [
    row('1', { author: person('bo') }),
    row('2', {
      author: person('Mira'),
      review: { state: 'waiting', wants_me: true },
    }),
    row('3', {
      author: person('bo'),
      review: { state: 'waiting', wants_me: true },
    }),
    row('4', { author: person('bo'), assignees: [person('mira')] }),
  ]

  it('has each row once, and what I wrote first', () => {
    expect(
      groupRows('pull_request', rows, [
        {
          worker: 'harbor',
          host: 'git.example.com',
          me: 'mira',
        } as WorkerSource,
      ]).map(({ label, rows }) => [label, ...keys(rows)]),
    ).toEqual([
      ['Written by me', '2'],
      ['Waiting for my review', '3'],
      ['Assigned to me', '4'],
      ['Others', '1'],
    ])
  })

  it('knows me by the source, not by the name of the sign-in, and not when there are two', () => {
    const source = (me: string) =>
      ({
        worker: 'harbor',
        host: 'git.example.com',
        account: `${me} at work`,
        me,
      }) as WorkerSource
    const mine = [row('1', { account: null, author: person('mira') })]
    const first = (sources: WorkerSource[]) =>
      groupRows('pull_request', mine, sources)[0].key
    expect(first([source('mira')])).toBe('authored')
    expect(first([source('mira'), source('bo')])).toBe('others')
  })
})

describe('the one word of a row', () => {
  it('says the most pressing thing', () => {
    // Everything at once; each step takes the most pressing one away.
    const all: Partial<ItemRow> = {
      state: { category: 'draft' },
      checks: failed,
      merge: { state: 'conflict' },
      review: { state: 'changes_requested', wants_me: true },
    }
    const steps: Partial<ItemRow>[] = [
      {},
      { merge: { state: 'unknown' } },
      { checks: running },
      { review: { state: 'waiting', wants_me: true } },
      { state: { category: 'open' } },
      { review: { state: 'waiting' } },
      { checks: passed },
      { review: { state: 'approved' } },
      { merge: { state: 'waiting', queue: { position: 2, state: 'queued' } } },
      { merge: { state: 'waiting' } },
      { merge: { state: 'ready' } },
      { merge: null, review: { state: 'none' } },
      { checks: null },
      { state: { category: 'merged' }, checks: failed },
    ]
    let now = all
    const said = steps.map((step) => {
      now = { ...now, ...step }
      return rowStatus(row('1', now))?.label ?? null
    })
    expect(said).toEqual([
      // Its checks may be older than the conflict.
      'Has conflicts',
      'Checks failing',
      'Changes requested',
      'Draft',
      'Your review',
      'Checks running',
      'Review required',
      // Nobody knows yet whether it can go in.
      'Approved',
      'Waits its turn',
      'Waits for its checks',
      'Ready to merge',
      'Checks passing',
      null,
      null,
    ])
  })

  it('calls nothing ready that the service holds back', () => {
    expect(
      rowStatus(
        row('1', {
          checks: passed,
          review: { state: 'approved' },
          merge: { state: 'blocked' },
        }),
      )?.label,
    ).toBe("Can't be merged yet")
  })

  it('is what the worker says, whatever the rest looks like', () => {
    const branch = { head: 'bell', base: 'main', head_sha: 'a1' }
    const said = (waits_for?: string | null) =>
      rowStatus(row('1', { branch, checks: failed, waits_for }))?.label
    expect(
      [
        'conflict',
        'draft',
        'my_review',
        'review',
        'behind',
        'queue',
        'ready',
        'blocked',
      ].map(said),
    ).toEqual([
      'Has conflicts',
      'Draft',
      'Your review',
      'Review required',
      'Behind main',
      'Waits its turn',
      'Ready to merge',
      "Can't be merged yet",
    ])
    // It knows the field and has nothing to say, or a word from later.
    expect(said(null)).toBeUndefined()
    expect(said('tide')).toBeUndefined()
    const known = { review: { state: 'approved' as const }, waits_for: null }
    expect(rowStatus(row('1', known))?.label).toBe('Approved')
    // It doesn't know the field.
    expect(said(undefined)).toBe('Checks failing')
  })
})

it.each<[string, Partial<ItemRow>, string | undefined]>([
  ['where no review is asked for', { checks: passed }, 'Ready to merge'],
  ['without any checks', {}, 'Ready to merge'],
  [
    'although an optional check has failed',
    { checks: failed },
    'Checks failing',
  ],
  ['while an optional check runs', { checks: running }, 'Checks running'],
])('takes the service’s word for ready %s', (_, more, label) => {
  const one = row('1', { merge: { state: 'ready' }, ...more })
  expect(rowStatus(one)?.label).toBe(label)
})

it('goes by checks and reviews where the service says nothing about merging', () => {
  const review = { state: 'approved' } as const
  const words = [
    { checks: passed, review },
    { checks: passed },
    { review },
  ].map((more) => rowStatus(row('1', more))?.label)
  expect(words).toEqual(['Ready to merge', 'Checks passing', 'Approved'])
})

describe('order', () => {
  const size = (additions: number) => ({ additions, deletions: 0, files: 1 })

  it('puts what can be merged first, then the small ones', () => {
    const rows = [
      row('1', { merge: { state: 'conflict' } }),
      row('2', { checks: passed, size: size(90) }),
      row('3', { checks: passed, review: { state: 'approved' } }),
      row('4', { checks: passed, size: size(5) }),
      row('5'),
    ]
    expect(keys(sortRows(rows, 'ready', false))).toEqual([
      '3',
      '4',
      '2',
      '5',
      '1',
    ])
  })

  it('goes by the service’s word, and leaves one in the queue to it', () => {
    const queue = { position: 1, state: 'queued' }
    const rows = [
      row('1', { checks: passed, merge: { state: 'waiting', queue } }),
      row('2', { checks: passed, merge: { state: 'ready' } }),
      row('3', { checks: passed, merge: { state: 'blocked' } }),
    ]
    expect(keys(sortRows(rows, 'ready', false))[0]).toBe('2')
    // Mine: what waits for me comes before what goes in by itself.
    expect(keys(sortRows(rows, 'blocked', true))[0]).toBe('3')
  })

  it('goes by the worker’s word before the details of it are read', () => {
    const rows = [
      row('1', { state: { category: 'draft' }, waits_for: 'draft' }),
      row('2', { waits_for: 'failed_checks' }),
      row('3', { waits_for: 'changes_requested' }),
      row('4', { waits_for: 'queue' }),
    ]
    expect(keys(sortRows(rows, 'blocked', true))).toEqual(['3', '2', '1', '4'])
  })

  it('keeps one that can go in first, and one in the queue last, whatever else they wait for', () => {
    const queue = { position: 1, state: 'queued' }
    const rows = [
      row('1', { checks: passed, merge: { state: 'blocked' } }),
      row('2', {
        checks: passed,
        merge: { state: 'ready' },
        review: { state: 'waiting', wants_me: true },
      }),
      row('3', { checks: running, merge: { state: 'waiting', queue } }),
    ]
    expect(keys(sortRows(rows, 'ready', false))[0]).toBe('2')
    expect(keys(sortRows(rows, 'blocked', true)).at(-1)).toBe('3')
  })

  it('puts a row of unknown size last, whichever way it goes', () => {
    const rows = [
      row('1'),
      row('2', { size: size(5) }),
      row('3', { size: size(9) }),
    ]
    expect(keys(sortRows(rows, 'largest', false))).toEqual(['3', '2', '1'])
    expect(keys(sortRows(rows, 'smallest', false))).toEqual(['2', '3', '1'])
  })

  it('puts the best match first while somebody searches', () => {
    const rows = [
      row('1', { title: 'Lamps' }),
      row('2', { title: 'High water in the harbour' }),
      row('3', { title: 'Harbour lamps' }),
    ]
    expect(keys(sortRows(rows, 'ready', false, 'harbour lamps'))).toEqual([
      '3',
      '2',
      '1',
    ])
  })

  it('counts words that stand in the title, the branch and the author', () => {
    const rows = [
      row('1', { title: 'Unrelated', author: null }),
      row('2', { title: 'Notes on the layout' }),
      row('3', { title: 'Fix the layout', author: person('julius') }),
      row('4', {
        title: 'Unrelated',
        branch: { head: 'fix/layout', base: 'main', head_sha: 'a' },
        author: person('julius'),
      }),
    ]
    const found = (text: string) => keys(sortRows(rows, 'updated', false, text))
    expect(found('layout julius')).toEqual(['4', '3', '2', '1'])
    // Shown in the row, so it isn't marked as found in the text.
    expect(matchScore(rows[3], 'layout julius')).toBeGreaterThan(
      FOUND_ELSEWHERE,
    )
    expect(matchScore(rows[0], 'undefined')).toBe(FOUND_ELSEWHERE)
  })

  it('puts the one that is named before those that mention its number', () => {
    const rows = [
      row('15', { title: 'Fix #14 columns', author: person('julius') }),
      row('14', { title: 'Update docs', author: person('julius') }),
    ]
    for (const text of ['#14', '#14 julius', 'julius 14'])
      expect(keys(sortRows(rows, 'updated', false, text))).toEqual(['14', '15'])
    expect(matchScore(rows[1], '#14 hidden')).toBe(FOUND_ELSEWHERE)
    const phases = [
      row('2', { title: 'Phase 1' }),
      row('1', { title: 'Phase 2: API' }),
    ]
    expect(keys(sortRows(phases, 'updated', false, 'phase 2'))).toEqual([
      '1',
      '2',
    ])
  })
})

describe('the rows at hand', () => {
  const at = { state: 'open' as const, places: [], filters: {}, text: '' }

  it('stay when they don’t say what is asked', () => {
    const rows = [
      row('1', { checks: failed }),
      row('2', { checks: passed }),
      row('3'),
    ]
    expect(
      keys(narrowRows(rows, { ...at, filters: { checks: 'passed' } })),
    ).toEqual(['2', '3'])
  })

  it('open by address, also of a page below, and by number when it is one', () => {
    const rows = [row('48'), row('482'), row('7'), row('7', { id: 'other' })]
    const found = (text: string) => findRow(rows, text)?.key
    expect(found('https://git.example.com/quay/tide/pull/48/files?w=1')).toBe(
      '48',
    )
    expect(found('#482')).toBe('482')
    expect(found('#7')).toBeUndefined()
    expect(found('https://git.example.com/quay/tide')).toBeUndefined()
  })
})
