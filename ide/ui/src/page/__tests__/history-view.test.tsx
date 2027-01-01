import type { ReactElement } from 'react'
import { expect, it, vi } from 'vitest'
import { gitRevert } from '../git-actions'
import { HistoryView } from '../HistoryView'
import { refuseUnderAgents } from '../working-chats'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))
// The real components are supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui', () => {
  const Pass = () => null
  return {
    Button: Pass,
    ConfirmDialog: Pass,
    EmptyState: Pass,
    IconButton: Pass,
    Input: Pass,
    SearchField: Pass,
    Skeleton: Pass,
    StatusPanel: Pass,
    uiClasses: {},
  }
})
vi.mock('../TextDialog', () => ({ TextDialog: () => null }))
vi.mock('../git-log', async (original) => ({
  ...(await original<typeof import('../git-log')>()),
  gitLog: vi.fn(async () => [{ sha: 'abc1234def', short: 'abc1234', subject: 'one', author: 'a', time: 0, parents: [], refs: [] }]),
  gitCommitDetails: vi.fn(async () => ({ files: [], message: 'one' })),
}))
vi.mock('../git-actions', async (original) => ({
  ...(await original<typeof import('../git-actions')>()),
  gitRevert: vi.fn(async () => {}),
}))
vi.mock('../working-chats', () => ({ refuseUnderAgents: vi.fn() }))

type Element = { props?: Record<string, unknown> } | null
/** The first element in `node` that `test` accepts. */
function find(node: unknown, test: (props: Record<string, unknown>) => boolean): Record<string, unknown> | null {
  if (Array.isArray(node)) {
    for (const child of node) {
      const hit = find(child, test)
      if (hit) return hit
    }
    return null
  }
  const props = typeof node === 'object' ? (node as Element)?.props : undefined
  if (props === undefined) return null
  return test(props) ? props : find(props.children, test)
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

it('reverts a commit only when no chat is at work in the checkout', async () => {
  const props = {
    host: {} as never,
    root: '/repo',
    refreshEpoch: 0,
    activeSource: null,
    activePath: null,
    onOpenDiff: () => {},
    onChanged: () => {},
  }
  const view = mount(HistoryView as unknown as (props: unknown) => ReactElement, props)
  await settle()
  const revert = async () => {
    const label = (node: unknown): boolean =>
      typeof node === 'string' ? /^\s*Revert/.test(node) : Array.isArray(node) && node.some(label)
    const button = find(view.result, (p) => 'onClick' in p && label(p.children))
    ;(button as { onClick(): void }).onClick()
    const dialog = find(view.result, (p) => p.confirmLabel === 'Revert commit') as { open: boolean; onConfirm(): void }
    expect(dialog.open).toBe(true)
    dialog.onConfirm()
    await settle()
  }
  vi.mocked(refuseUnderAgents).mockRejectedValueOnce(new Error('“Fix the login” is working in shop'))
  await revert()
  expect(refuseUnderAgents).toHaveBeenCalledWith(props.host, '/repo')
  expect(gitRevert).not.toHaveBeenCalled()

  await revert()
  expect(gitRevert).toHaveBeenCalledWith(props.host, '/repo', 'abc1234def')
  view.unmount()
})
