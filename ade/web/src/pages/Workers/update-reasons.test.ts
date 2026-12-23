import { describe, expect, it, vi } from 'vitest'
import type { ExtensionIii } from '@/types/injectable-ui'
import {
  updateProvider,
  updateReasons,
  watchUpdateReport,
} from './update-reasons'

const checkedAt = '2026-06-05T08:00:00+02:00'
const item = {
  name: 'sample',
  current: '1.0.0',
  latest: '1.1.0',
  reason: 'Waiting for review',
}
const row = { name: item.name, version: item.current, resolved: null }
const lookup = updateReasons({ checkedAt, packages: [item] })

describe('Registry package update notes', () => {
  it('matches a pin or a resolved channel and includes the report time', () => {
    const note = { checkedAt, reason: item.reason }
    expect(lookup(row, item.latest)).toEqual(note)
    expect(
      lookup(
        { ...row, version: 'latest', resolved: item.current },
        item.latest,
      ),
    ).toEqual(note)
  })
  it('accepts Z and colon-separated offsets but rejects a missing zone or compact offset', () => {
    const find = (zone: string) =>
      updateReasons({
        checkedAt: `2026-06-05T08:00:00${zone}`,
        packages: [item],
      })(row, item.latest)
    expect(find('Z')).not.toBeNull()
    expect(find('-03:30')).not.toBeNull()
    expect(find('')).toBeNull()
    expect(find('+0000')).toBeNull()
  })
  it('ignores other packages, versions, and rows without an update', () => {
    expect(lookup({ ...row, name: 'other' }, item.latest)).toBeNull()
    expect(lookup({ ...row, version: '1.0.1' }, item.latest)).toBeNull()
    expect(lookup(row, '1.2.0')).toBeNull()
    expect(lookup(row, null)).toBeNull()
  })
  it('enforces report and reason limits for the whole report', () => {
    const other = { ...item, name: 'other', reason: 'x'.repeat(500) }
    const packages = [item, ...Array(999).fill(other)]
    expect(updateReasons({ checkedAt, packages })(row, item.latest)).toEqual({
      checkedAt,
      reason: item.reason,
    })
    for (const bad of [
      [...packages, other],
      [item, { ...other, reason: 'x'.repeat(501) }],
    ]) {
      const find = updateReasons({ checkedAt, packages: bad })
      expect(find(row, item.latest)).toBeNull()
    }
  })
  it('drops missing, malformed and ambiguous reports', () => {
    for (const bad of [
      null,
      {},
      { checkedAt, packages: [null] },
      { checkedAt, packages: [item, item] },
    ]) {
      expect(updateReasons(bad)(row, item.latest)).toBeNull()
    }
  })
})

describe('Registry update provider', () => {
  const file = 'compose.yaml'
  const status = { file, namespace: 'project' }
  const list = { projects: [status] }
  const worker = {
    id: 'one',
    name: 'package-updates',
    namespace: 'project',
    status: 'connected',
  }
  const other = { ...worker, id: 'two', namespace: 'other' }

  it('selects the single live provider in the running project namespace', () => {
    expect(updateProvider([other, worker], status, list, file)).toEqual({
      id: 'one',
      namespace: 'project',
    })
    for (const workers of [
      [],
      [other],
      [{ ...worker, status: 'disconnected' }],
      [{ ...worker, namespace: undefined }],
      [worker, { ...worker, id: 'two' }],
    ]) {
      expect(updateProvider(workers, status, list, file)).toBeNull()
    }
  })

  it('skips missing, inconsistent and shared project identities', () => {
    const another = { ...status, file: 'another.yaml' }
    for (const projects of [[], [another], [status, another]]) {
      expect(updateProvider([worker], status, { projects }, file)).toBeNull()
    }
    expect(updateProvider([worker], status, null, file)).toBeNull()
    expect(updateProvider([worker], another, list, file)).toBeNull()
  })
})

it('drops superseded and disposed report reads and releases the subscription', async () => {
  const flush = () => new Promise((resolve) => setTimeout(resolve, 0))
  const call = vi
    .fn()
    .mockResolvedValueOnce('stale')
    .mockResolvedValueOnce('fresh')
    .mockResolvedValueOnce('late')
  const offHandler = vi.fn()
  const offObserver = vi.fn()
  const offConnection = vi.fn()
  const on = vi.fn((_id: string, _handler: () => void) => offHandler)
  const client: ExtensionIii = {
    browserId: 'tab',
    call,
    trigger: call,
    on,
    observe: () => offObserver,
    addConnectionStateListener: (listener) => {
      listener('connected')
      return offConnection
    },
  }
  const publish = vi.fn()
  const stop = watchUpdateReport(client, 'project', publish)
  const changed = on.mock.calls[0][1]
  changed()
  await flush()
  expect(publish.mock.calls).toEqual([['fresh']])
  changed()
  stop()
  await flush()
  expect(publish.mock.calls).toEqual([['fresh']])
  for (const off of [offHandler, offObserver, offConnection])
    expect(off).toHaveBeenCalledOnce()
})
