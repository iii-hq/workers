// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { VscodePage } from '../src/page/index'

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children: ReactNode }) => <>{children}</>
  return {
    Button: box,
    EmptyState: box,
    IconButton: box,
    List: box,
    ListItem: ({ label, onClick }: { label: ReactNode; onClick: () => void }) => (
      <button type="button" onClick={onClick}>
        {label}
      </button>
    ),
    PageHeader: ({ description }: { description: ReactNode }) => <>{description}</>,
    PageMain: box,
    PageShell: box,
    StatusPanel: ({ detail }: { detail: string }) => <>{detail}</>,
  }
})

it('keeps the chosen folder after a failed start and restores commands without starting twice', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  let reject!: (error: Error) => void
  const call = vi.fn(
    () =>
      new Promise((_, fail) => {
        reject = fail
      }),
  )
  const host = { iii: { call }, workspace: { recentDirectories: () => ['/repo'] } } as unknown as Host
  let active = 0
  const commands = {
    register: () => {
      active++
      return () => {
        active--
      }
    },
  }
  const show = (mode: 'hidden' | 'visible') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <VscodePage host={host} commands={commands} tabId="one" panelSide="left" />
        </Activity>,
      )
    })
  try {
    await show('visible')
    await act(async () => container.querySelector('button')?.click())
    expect(container.querySelector('[data-unmount-when-left]')).not.toBeNull()
    await act(async () => reject(new Error('Unavailable')))
    expect(container.querySelector('[data-unmount-when-left]')).toBeNull()
    await show('hidden')
    expect(active).toBe(0)
    await show('visible')
    expect(active).toBe(1)
    expect(container.textContent).toContain('/repo')
    expect(container.textContent).toContain('Unavailable')
    expect(call).toHaveBeenCalledTimes(1)
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
