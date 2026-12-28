import { expect, it } from 'vitest'
import type { WorkerSource } from '../api/queries'
import type { ItemRow } from '../types'
import { isSame, itemAt } from './address'

const source = (worker: string, host: string, more = {}) =>
  ({ worker, host, kinds: ['pull_request', 'issue'], ...more }) as WorkerSource
const sources = [
  source('hub', 'git.example.com'),
  source('lab', 'lab.example.com:8443'),
  source('desk', 'acme.atlassian.net', { kinds: ['issue'] }),
  source('desk', 'jira.example.com', { kinds: ['issue'] }),
  source('hub', 'out.example.com', { problem: { code: 'not_signed_in' } }),
]
const idAt = (text: string) => itemAt(text, sources)?.id

it('finds the item an address means, on whichever page of it', () => {
  expect(
    itemAt('https://git.example.com/Quay/Tide/pull/48/files?w=1', sources),
  ).toEqual({
    worker: 'hub',
    id: 'pull_request:git.example.com/quay/tide#48',
  })
  expect(idAt('https://git.example.com/quay/tide/issues/7#comment-1')).toBe(
    'issue:git.example.com/quay/tide#7',
  )
  expect(
    idAt(
      'https://lab.example.com:8443/quay/north/tide/-/merge_requests/3/diffs',
    ),
  ).toBe('pull_request:lab.example.com:8443/quay/north/tide#3')
})

it('reads the addresses of Jira', () => {
  const shop = 'issue:acme.atlassian.net/shop#shop-7'
  for (const path of [
    'browse/SHOP-7',
    'browse/SHOP-7/?focusedCommentId=1',
    'jira/software/projects/SHOP/boards/2?selectedIssue=SHOP-7',
    'jira/software/projects/SHOP/issues/SHOP-7',
  ])
    expect(idAt(`https://acme.atlassian.net/${path}`)).toBe(shop)
  expect(idAt('https://jira.example.com/jira/browse/SHOP-7')).toBe(
    'issue:jira.example.com/jira/shop#shop-7',
  )
})

it('goes by what a worker says of its own addresses', () => {
  const own = source('harbor', 'harbor.example', {
    paths: {
      pull_request: ['/{scope}/changes/{key}', '/c/{scope}/+/{key}'],
      issue: ['/issue/{key}'],
    },
  })
  const at = (path: string, isWhole = false) =>
    itemAt(`https://harbor.example/${path}`, [own], isWhole)?.id
  const change = 'pull_request:harbor.example/quay/tide#7'
  expect(at('quay/tide/changes/7')).toBe(change)
  expect(at('c/quay/tide/+/7/', true)).toBe(change)
  // The scope is in the key.
  expect(at('issue/SHOP-7')).toBe('issue:harbor.example/shop#shop-7')
  expect(at('issue/night-shift-12')).toBe(
    'issue:harbor.example/night-shift#night-shift-12',
  )
  expect(at('issue/7')).toBeUndefined()
  expect(at('quay/tide/changes/new')).toBeUndefined()
  expect(at('quay/tide/changes/7/files')).toBe(change)
  expect(at('quay/tide/changes/7/files', true)).toBeUndefined()
  expect(at('quay/tide/changes/72')).not.toBe(change)
  // Then no other service's are guessed, and a dot is a dot.
  expect(at('quay/tide/pull/7')).toBeUndefined()
  expect(at('browse/SHOP-7')).toBeUndefined()
  const odd = (path: string) =>
    itemAt('https://harbor.example/a/v1x/3/3', [
      { ...own, paths: { pull_request: [path] } },
    ])
  expect(odd('/{scope}/v1.x/{key}')).toBeNull()
  expect(odd('/{scope}/v1x/{key}/{key}')).toBeNull()
  expect(odd('/{scope}/v1x/{key}')).not.toBeNull()
})

it('leaves other addresses to the search', () => {
  for (const text of [
    'https://git.example.com/quay/tide',
    'https://git.example.com/quay/tide/pull/new',
    'https://elsewhere.example.com/quay/tide/pull/48',
    'https://out.example.com/quay/tide/pull/48',
    'https://acme.atlassian.net/jira/software/projects/SHOP/boards/2',
    'https://acme.atlassian.net/browse/SHOP',
    'https://jira.example.com/board?selectedIssue=SHOP-7',
    'timetable',
  ])
    expect(idAt(text)).toBeUndefined()
})

it('knows a row that was moved by its lasting id, on its own host only', () => {
  const row = (id: string, host: string, ref?: string) =>
    ({ id, host, ref, worker: 'jira' }) as ItemRow
  const before = row('issue:a/old#3', 'a', '10007')
  const open = { worker: 'jira', id: before.id, row: before }
  expect(isSame(row('issue:a/new#7', 'a', '10007'), open)).toBe(true)
  expect(isSame(row('issue:b/new#7', 'b', '10007'), open)).toBe(false)
  expect(isSame(row('issue:a/new#8', 'a'), open)).toBe(false)
  expect(isSame(before, null)).toBe(false)
})
