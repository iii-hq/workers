// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { PdfPage } from './index'

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Badge: box,
    Button: box,
    EmptyState: box,
    PageHeader: box,
    PageShell: box,
    StatusPanel: box,
    Tooltip: box,
    TooltipTrigger: box,
    TooltipContent: box,
    uiClasses: {},
  }
})

it('keeps a classified PDF and restores the file command without another read', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const call = vi.fn(async () => ({
    document_type: 'scanned',
    confidence: 1,
    page_count: 1,
    pages_needing_ocr: [1],
    ocr_reasons: [{ page: 1, reasons: ['scanned'] }],
    elapsed_ms: 10,
  }))
  const host = { iii: { call } } as unknown as Host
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
          <PdfPage host={host} commands={commands} />
        </Activity>,
      )
    })
  try {
    await show('visible')
    const file = { name: 'invoice.pdf', arrayBuffer: async () => new ArrayBuffer(1) }
    const input = container.querySelector('input')!
    Object.defineProperty(input, 'files', { value: [file] })
    await act(async () => {
      input.dispatchEvent(new Event('change', { bubbles: true }))
    })
    expect(container.textContent).toContain('a raster page')
    await show('hidden')
    expect(active).toBe(0)
    await show('visible')
    expect(active).toBe(1)
    expect(container.textContent).toContain('invoice.pdf')
    expect(container.textContent).toContain('a raster page')
    expect(call).toHaveBeenCalledTimes(1)
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
