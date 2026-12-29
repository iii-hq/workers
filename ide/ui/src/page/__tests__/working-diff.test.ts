import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import { useWorkingDiff } from '../use-git-log'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => {
  const { hooks } = await import('./bare-hooks')
  return { ...(await original<typeof import('react')>()), ...hooks, useLayoutEffect: hooks.useEffect, useId: () => 'id' }
})

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))
const changed = (path: string) => ({ exit_code: 0, stdout: `M\0${path}\0`, stdout_truncated: false })

describe('Show Diff with Working Tree', () => {
  it('keeps only the same folder, prefix and ref while reading again, and refreshes on a change', async () => {
    const call = vi.fn().mockResolvedValueOnce(changed('src/old.ts')).mockResolvedValue(changed('src/new.ts'))
    const host = { iii: { call, on: () => () => {} } } as unknown as Host
    const query = { root: '/repo/src', prefix: 'src/', ref: 'main', epoch: 1 }
    const read = ({ root, prefix, ref, epoch }: typeof query) => useWorkingDiff(host, root, prefix, ref, epoch)
    const first = mount(read, query)
    await settle()
    expect(first.result.files?.[0].view).toBe('old.ts')
    first.unmount()

    const next = mount(read, query)
    expect(next.result).toMatchObject({ status: 'Updating…', files: [{ view: 'old.ts' }] })
    await settle()
    expect(next.result).toMatchObject({ status: null, files: [{ view: 'new.ts' }] })
    next.rerender({ ...query, epoch: 2 })
    await settle()
    expect(call).toHaveBeenCalledTimes(3)
    for (const change of [{ root: '/other/src' }, { prefix: 'pkg/' }, { ref: 'other' }]) {
      next.rerender({ ...query, ...change })
      expect(next.result.files).toBeNull()
      await settle()
    }
    next.unmount()
  })

  it('keeps a timed-out comparison and forgets a refused one', async () => {
    const call = vi
      .fn()
      .mockResolvedValueOnce(changed('a.ts'))
      .mockRejectedValueOnce(Object.assign(new Error('offline'), { code: 'TIMEOUT' }))
      .mockRejectedValue(new Error('refused'))
    const host = { iii: { call, on: () => () => {} } } as unknown as Host
    const open = () => mount(() => useWorkingDiff(host, '/repo', '', 'main', 0), null)
    const first = open()
    await settle()
    first.unmount()
    const second = open()
    await settle()
    expect(second.result).toMatchObject({ error: 'offline', status: 'Not updated', files: [{ view: 'a.ts' }] })
    second.unmount()
    const third = open()
    await settle()
    expect(third.result).toMatchObject({ error: 'refused', files: null })
    third.unmount()
    const last = open()
    expect(last.result.files).toBeNull()
    last.unmount()
  })
})
