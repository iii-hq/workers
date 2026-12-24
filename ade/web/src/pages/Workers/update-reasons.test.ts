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
function reasons(input: unknown) {
  return updateReasons(input, 'project') ?? (() => null)
}
const lookup = reasons({ checkedAt, packages: [item] })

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
      reasons({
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
    expect(reasons({ checkedAt, packages })(row, item.latest)).toEqual({
      checkedAt,
      reason: item.reason,
    })
    for (const bad of [
      [...packages, other],
      [item, { ...other, reason: 'x'.repeat(501) }],
    ]) {
      const find = reasons({ checkedAt, packages: bad })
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
      expect(reasons(bad)(row, item.latest)).toBeNull()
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
    .mockResolvedValueOnce({ checkedAt, packages: [item] })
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
  expect(publish).toHaveBeenCalledOnce()
  expect(publish.mock.calls[0][0](row, item.latest)?.reason).toBe(item.reason)
  changed()
  stop()
  await flush()
  expect(publish).toHaveBeenCalledOnce()
  for (const off of [offHandler, offObserver, offConnection])
    expect(off).toHaveBeenCalledOnce()
})

it('warns once per failed read without logging provider data and accepts null silently', async () => {
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
  const call = vi
    .fn()
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce({ code: 'TIMEOUT', message: 'private' })
    .mockRejectedValueOnce({ code: 'function_not_found' })
    .mockRejectedValueOnce({ code: 'NAMESPACE_FORBIDDEN' })
    .mockRejectedValueOnce({ code: 'private', message: 'private' })
    .mockResolvedValueOnce({
      checkedAt,
      packages: [item, { ...item, reason: 'private'.repeat(100) }],
    })
  const on = vi.fn((_id: string, _handler: () => void) => () => {})
  const publish = vi.fn()
  const stop = watchUpdateReport(
    {
      browserId: 'tab',
      call,
      trigger: call,
      on,
      observe: () => () => {},
      addConnectionStateListener: (listener) => {
        listener('connected')
        return () => {}
      },
    },
    'deployment',
    publish,
  )
  try {
    await vi.waitFor(() => expect(publish).toHaveBeenCalledTimes(1))
    expect(warn).not.toHaveBeenCalled()
    const changed = on.mock.calls[0][1]
    for (const message of [
      'timed out',
      'was not found',
      'was refused',
      'call failed',
      'packages.1.reason (too_big)',
    ]) {
      changed()
      await vi.waitFor(() =>
        expect(warn).toHaveBeenLastCalledWith(expect.stringContaining(message)),
      )
    }
    expect(warn).toHaveBeenCalledTimes(5)
    for (const [message] of warn.mock.calls) {
      expect(message).toContain('package-updates::status')
      expect(message).toContain('deployment')
    }
    expect(JSON.stringify(warn.mock.calls)).not.toContain('private')
    expect(publish).toHaveBeenCalledTimes(6)
    for (const [value] of publish.mock.calls) expect(value).toBeNull()
  } finally {
    stop()
    warn.mockRestore()
  }
})

it.each(['on', 'observe'] as const)(
  'warns when %s throws but still reads the report on open and reconnect',
  async (method) => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const call = vi
      .fn()
      .mockResolvedValueOnce({ checkedAt, packages: [item] })
      .mockResolvedValueOnce(null)
    const offHandler = vi.fn()
    const fail = () => {
      throw new Error('private details')
    }
    const listen = vi.fn<ExtensionIii['addConnectionStateListener']>(
      (listener) => {
        listener('connected')
        return () => {}
      },
    )
    const publish = vi.fn()
    const stop = watchUpdateReport(
      {
        browserId: 'tab',
        call,
        trigger: call,
        on: method === 'on' ? fail : () => offHandler,
        observe: fail,
        addConnectionStateListener: listen,
      },
      'deployment',
      publish,
    )
    try {
      await vi.waitFor(() => expect(publish).toHaveBeenCalledOnce())
      expect(publish.mock.calls[0][0](row, item.latest)?.reason).toBe(
        item.reason,
      )
      const connection = listen.mock.calls[0][0]
      connection('disconnected')
      connection('connected')
      await vi.waitFor(() => expect(publish).toHaveBeenCalledTimes(3))
      expect(publish).toHaveBeenLastCalledWith(null)
      expect(call).toHaveBeenCalledTimes(2)
      expect(warn).toHaveBeenCalledExactlyOnceWith(
        'Could not subscribe to package-updates::on-changed in namespace deployment. Notes will refresh only on reconnect or when you reopen the view.',
      )
    } finally {
      warn.mockRestore()
      stop()
    }
    if (method === 'observe') expect(offHandler).toHaveBeenCalledOnce()
  },
)
