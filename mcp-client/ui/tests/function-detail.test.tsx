// @vitest-environment jsdom
import type { Host, PageCommand } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { Api } from '../src/api'
import { FunctionDetail } from '../src/FunctionDetail'
import { functionRows } from '../src/presentation'
import { server } from './fixtures/servers'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children }: { children: ReactNode }) => <div>{children}</div>
  const Null = () => null
  return {
    Button: 'button',
    Chip: Box,
    KeyCombo: Null,
    SegmentedControl: Null,
    ShadcnTabsContent: Box,
    Skeleton: Null,
    StatusPanel: ({ action }: { action: ReactNode }) => <div>{action}</div>,
    Tabs: Box,
    TabsContent: Null,
    TabsList: Null,
    TabsTrigger: Null,
    TerminalCommandLine: Null,
    useConfirm: () => ({}),
  }
})
vi.mock('../src/ResultView', () => ({ ResultView: () => null }))
vi.mock('../src/SchemaTable', () => ({ SchemaTable: () => null, CopyIconButton: () => null }))

it('waits for the current tool contract before enabling Run and its shortcut', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  let reject: (error: Error) => void = () => {}
  const functionInfo = vi.fn().mockResolvedValue({ request_schema: {} })
  const api = { functionInfo } as unknown as Api
  let command: PageCommand | undefined
  const commands = {
    register: (items: readonly PageCommand[]) => {
      command = items.find((item) => item.id === 'run-test')
      return () => { command = undefined }
    },
  }
  const show = () => {
    const current = server()
    return act(async () => root.render(
      <FunctionDetail host={{} as Host} api={api} server={current} row={functionRows(current, [])[0]} commands={commands} fresh />
    ))
  }
  try {
    await show()
    const run = container.querySelector<HTMLButtonElement>('.mcp-ui-run button')!
    expect(run.disabled).toBe(false)
    functionInfo.mockImplementationOnce(() => new Promise((_, fail) => { reject = fail }))
    await show()
    expect(run.disabled).toBe(true)
    expect(command?.enabled?.()).toBe(false)
    await act(async () => reject(new Error('Try later')))
    expect(run.disabled).toBe(true)
    await act(async () => [...container.querySelectorAll('button')].find((button) => button.textContent === 'Retry')!.click())
    expect(container.querySelector('.mcp-ui-run button')).toBe(run)
    expect(run.disabled).toBe(false)
    expect(command?.enabled?.()).toBe(true)
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
