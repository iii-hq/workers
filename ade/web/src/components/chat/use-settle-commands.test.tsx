// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { SettledLine } from '@/components/sidebar/RowSettle'
import type { PageCommand } from '@/types/injectable-ui'
import { useSettleCommands } from './use-settle-commands'

let root: Root
let host: HTMLElement
let commands: readonly PageCommand[]
const api = {
  register: vi.fn((next: readonly PageCommand[]) => {
    commands = next
    return () => {
      commands = []
    }
  }),
}
const settle = {
  available: true,
  settle: vi.fn(),
  reopen: vi.fn(),
  isSettled: vi.fn(),
  again: vi.fn(),
}

function Chat({
  chat = { id: 'a' },
  view = { state: 'open' },
  available = true,
}: Partial<Parameters<typeof useSettleCommands>[0]> & { available?: boolean }) {
  useSettleCommands({
    commands: api,
    settle: { ...settle, available },
    chat,
    view,
  })
  return null
}
const render = (props: Parameters<typeof Chat>[0] = {}) =>
  act(async () => root.render(<Chat {...props} />))
const offered = () =>
  commands.filter((c) => c.enabled?.() !== false).map((c) => c.title)
const run = (title: string) => commands.find((c) => c.title === title)?.run()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  commands = []
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('settles the open chat from the palette, and opens it again', async () => {
  await render()
  expect(offered()).toEqual(['Settle chat'])
  run('Settle chat')
  expect(settle.settle).toHaveBeenCalledExactlyOnceWith(['a'])
  await render({ view: { state: 'soon' } })
  expect(offered()).toEqual(['Keep chat open'])
  await render({ view: { state: 'settled' } })
  expect(offered()).toEqual(['Reopen chat'])
  run('Reopen chat')
  expect(settle.reopen).toHaveBeenCalledExactlyOnceWith(['a'])
})

it('offers nothing for a draft, a sub-agent, one that is held, or without settling', async () => {
  for (const props of [
    { chat: { id: 'a', draft: true } },
    { chat: { id: 'a', parentId: 'b' } },
    { chat: null },
    { view: { state: 'held', note: 'Unpin it first' } as const },
  ]) {
    await render(props)
    expect(offered()).toEqual([])
  }
  await render({ available: false })
  expect(commands).toEqual([])
})

it('says above the composer that the chat is settled, or will be', async () => {
  const onReopen = vi.fn()
  const line = (state: 'soon' | 'settled', note?: string) =>
    act(async () =>
      root.render(
        <SettledLine state={state} note={note} onReopen={onReopen} />,
      ),
    )
  await line('settled')
  expect(host.textContent).toBe('Settled·Reopen')
  await line('soon', 'Settles when it’s done')
  expect(host.textContent).toBe('Settles when it’s done·Keep open')
  await act(async () => host.querySelector('button')?.click())
  expect(onReopen).toHaveBeenCalledOnce()
})
