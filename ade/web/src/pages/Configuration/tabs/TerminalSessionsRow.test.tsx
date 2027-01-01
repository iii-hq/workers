// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const saves = vi.hoisted(
  () => [] as { resolve: () => void; reject: (error: Error) => void }[],
)
vi.mock('@/lib/terminal-sessions', () => ({
  useTerminalSessions: () => ({ ask: true }),
  askAboutTerminalSessions: () =>
    new Promise<void>((resolve, reject) => saves.push({ resolve, reject })),
}))

import { TerminalSessionsRow } from './TerminalSessionsRow'

// Prevents: "Not saved" beside a setting that a later change did save.
it('says only that the latest change was not saved', async () => {
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  await act(async () => root.render(<TerminalSessionsRow />))
  const flip = () =>
    act(async () => host.querySelector<HTMLElement>('[role=switch]')?.click())
  await flip()
  await flip()
  await act(async () => saves[1]?.resolve())
  await act(async () => saves[0]?.reject(new Error('Invocation timeout')))
  expect(host.textContent).not.toContain('Not saved')
  await flip()
  await act(async () => saves[2]?.reject(new Error('the disk is full')))
  expect(host.textContent).toContain('Not saved: the disk is full')
  await act(async () => root.unmount())
})
