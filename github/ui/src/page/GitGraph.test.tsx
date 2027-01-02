// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { GitGraph } from './GitGraph'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
vi.mock('@iii-dev/console-ui', () => {
  const Passthrough = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Badge: Passthrough,
    Button: Passthrough,
    EmptyState: Passthrough,
    ErrorBoundary: Passthrough,
    IconButton: Passthrough,
    Skeleton: Passthrough,
    StatusDot: Passthrough,
    StatusPanel: Passthrough,
    Toolbar: Passthrough,
  }
})
vi.mock('@iii-dev/console-ui/format', () => ({ formatRelative: () => '' }))
vi.mock('@iii-dev/console-ui/hooks', async (original) => ({
  ...(await original<typeof import('@iii-dev/console-ui/hooks')>()),
  useContainerNarrow: () => ({ ref: { current: null }, narrow: false }),
}))
vi.mock('./result-views', () => ({ ResultView: () => null }))

it('reads the history and a commit in the way that runs git and nothing else', async () => {
  const hash = 'a'.repeat(40)
  const line = [hash, '', 'HEAD -> main', 't', '1', 'one'].join('\u001f')
  const call = vi.fn(async (_id: string, _payload: { command: string; args: string[] }) => ({
    exit_code: 0,
    stdout: line,
    stderr: '',
    stdout_truncated: false,
  }))
  const host = {
    iii: { browserId: 'b', call, on: () => () => {}, observe: () => () => {} },
  } as unknown as Host
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  await act(async () => root.render(<GitGraph host={host} />))
  await act(async () => container.querySelector<HTMLElement>('.gh-ui-graph-row')!.click())

  expect(call.mock.calls.map(([id, { command, args }]) => [id, command, ...args.slice(0, 2)])).toEqual([
    ['shell::exec', 'git', '--no-optional-locks', 'log'],
    ['shell::exec', 'git', '--no-optional-locks', 'show'],
  ])
  act(() => root.unmount())
})
