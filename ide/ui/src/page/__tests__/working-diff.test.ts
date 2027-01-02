import type { Host } from '@iii-dev/console-ui'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { BranchChangesView } from '../BranchChangesView'
import type { ChangeRow, TreeEntry } from '../commit-tree'
import { GitCompareFiles } from '../GitCompareFiles'
import { useWorkingDiff } from '../use-git-log'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => {
  const { hooks } = await import('./bare-hooks')
  return { ...(await original<typeof import('react')>()), ...hooks, useLayoutEffect: hooks.useEffect, useId: () => 'id' }
})

const controls = vi.hoisted(() => ({ refresh: () => {}, open: () => {} }))
vi.mock('@iii-dev/console-ui', () => ({
  EmptyState: ({ title }: { title: string }) => title,
  Skeleton: () => 'Loading',
  IconButton: ({ label, onClick }: { label: string; onClick: () => void }) => {
    if (label === 'Refresh') controls.refresh = onClick
    return null
  },
}))
vi.mock('../ChangesTree', () => ({
  ChangesTree: ({ rows, onOpen }: { rows: ChangeRow<TreeEntry>[]; onOpen(entry: TreeEntry, pin: boolean): void }) => {
    const file = rows.find((row) => row.kind === 'file')
    if (!file) return null
    controls.open = () => onOpen(file.entry, true)
    return file.entry.path
  },
}))

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))
const changed = (path: string) => ({ exit_code: 0, stdout: `M\0${path}\0`, stdout_truncated: false })

const location = { exit_code: 0, stdout: '\n/repo\nmain\n' }
const clean = { exit_code: 0, stdout: '', stdout_truncated: false }
const sidebar = (host: Host, onOpenDiff = vi.fn()) =>
  mount(BranchChangesView, {
    host,
    root: '/repo',
    refName: 'main',
    refreshKey: 0,
    activeView: null,
    onOpenDiff,
    onClose: () => {},
  })

describe('Show Diff with Working Tree', () => {
  it('retries the repository lookup on Refresh after a failure', async () => {
    const call = vi
      .fn()
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce({ timed_out: true, exit_code: null })
      .mockResolvedValueOnce({ exit_code: 128, stderr: 'unknown HEAD' })
      .mockResolvedValueOnce(location)
      .mockResolvedValueOnce(clean)
    const view = sidebar({ iii: { call, on: () => () => {} } } as unknown as Host)
    for (const message of ['offline', 'git rev-parse timed out', 'unknown HEAD', 'No differences']) {
      await settle()
      const html = renderToStaticMarkup(view.result)
      expect(html).toContain(message)
      expect(html).not.toContain('Loading')
      if (message !== 'No differences') controls.refresh()
    }
    view.unmount()
  })

  it('both views wait for confirmation of an empty comparison', async () => {
    const call = vi
      .fn()
      .mockResolvedValueOnce(clean)
      .mockResolvedValueOnce(location)
      .mockReturnValue(new Promise(() => {}))
    const host = { iii: { call, on: () => () => {} } } as unknown as Host
    const compare = () => mount(() => useWorkingDiff(host, '/repo', '', 'main', 0), null)
    const first = compare()
    await settle()
    first.unmount()
    const view = sidebar(host)
    await settle()
    const log = compare()
    const props = { label: 'main', prefix: '', top: '/repo', state: log.result, onOpen: vi.fn(), onClose: vi.fn() }
    for (const element of [view.result, GitCompareFiles(props)]) {
      const html = renderToStaticMarkup(element)
      expect(html).toContain('Updating…')
      expect(html).not.toContain('No differences')
    }
    log.unmount()
    view.unmount()
  })

  it('opens a selected destination with the rename source from the new comparison', async () => {
    const rename = (from: string) => ({ ...clean, stdout: `R100\0${from}\0b.ts\0` })
    let finish: (answer: typeof clean) => void
    const pending = new Promise<typeof clean>((resolve) => {
      finish = resolve
    })
    const call = vi
      .fn()
      .mockResolvedValueOnce(rename('a.ts'))
      .mockResolvedValueOnce(location)
      .mockReturnValueOnce(pending)
    const host = { iii: { call, on: () => () => {} } } as unknown as Host
    const first = mount(() => useWorkingDiff(host, '/repo', '', 'main', 0), null)
    await settle()
    first.unmount()
    const open = vi.fn()
    const view = sidebar(host, open)
    await settle()
    expect(renderToStaticMarkup(view.result)).toContain('b.ts')
    controls.open()
    expect(open).not.toHaveBeenCalled()
    finish!(rename('c.ts'))
    await settle()
    expect(open).toHaveBeenCalledOnce()
    expect(open).toHaveBeenCalledWith('b.ts', { type: 'compare', ref: 'main', from: 'c.ts' }, true)
    view.unmount()
  })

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
