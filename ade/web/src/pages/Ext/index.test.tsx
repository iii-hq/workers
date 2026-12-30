// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { EngineHost } from '@/components/engine/EngineHost'
import { engineUi } from '@/components/engine/engine-ui'
import { registerExtPage, setWorkerPagesOff } from '@/lib/ui-slots'
import {
  extPageIdForScreen,
  parseWorkspaceTabs,
  type TabScreen,
} from '@/lib/workspace-tabs'
import { ExtPage } from '.'

describe('ExtPage missing-worker state', () => {
  const cleanups: Array<() => void> = []

  afterEach(() => {
    for (const cleanup of cleanups.splice(0)) cleanup()
  })

  it.each(['tower', 'ext:tower'])(
    'restores a stored %s tab, waits without an error, and renders it when its worker registers',
    async (legacyScreen) => {
      const [restored] = parseWorkspaceTabs({
        tabs: [{ id: 'restored', screens: [legacyScreen as TabScreen] }],
      })
      const pageId = extPageIdForScreen(restored.screens[0] as TabScreen)
      expect(pageId).toBe('control-plane')
      const container = document.createElement('div')
      const root = createRoot(container)
      cleanups.push(() => root.unmount())

      await act(() =>
        root.render(<ExtPage pageId={pageId ?? ''} onRequestClose={vi.fn()} />),
      )

      expect(container.textContent).toContain('Waiting for worker page')
      expect(container.textContent).not.toContain('Extension page not loaded')
      expect(container.innerHTML).toContain('aria-label="close panel"')

      await act(() => {
        const unregister = registerExtPage({
          id: 'control-plane',
          title: 'Control plane',
          scope: 'control-plane',
          path: 'control-plane/page.js',
          render: () => <div>Registered control plane</div>,
        })
        cleanups.unshift(unregister)
      })

      expect(container.textContent).toContain('Registered control plane')
      expect(container.textContent).not.toContain('Waiting for worker page')
    },
  )

  it('says when worker pages are off on this engine, and opens Engines', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response('{}')),
    )
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    cleanups.push(() => {
      act(() => {
        root.unmount()
        engineUi.reset()
        setWorkerPagesOff(false)
      })
      container.remove()
      vi.unstubAllGlobals()
    })
    setWorkerPagesOff(true)
    await act(async () =>
      root.render(
        <>
          <ExtPage pageId="ide" />
          <EngineHost />
        </>,
      ),
    )
    expect(container.textContent).toContain(
      'Worker pages are off on this engine',
    )
    expect(container.textContent).toContain('Trust this engine')
    expect(container.textContent).not.toContain('Waiting for worker')

    const open = [...container.querySelectorAll('button')].find(
      (b) => b.textContent === 'Open Engines',
    )
    await act(async () => open?.click())
    expect(document.querySelector('[data-engines-dialog]')).not.toBeNull()
  })
})
