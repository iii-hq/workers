// @vitest-environment jsdom

import type { Host, PageRegistration } from '@iii-dev/console-ui'
import { act, Activity, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from '../../page'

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

function mount() {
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
  const register = vi.fn<(page: PageRegistration) => void>()
  const host = { iii: { call }, pages: { register }, functionCalls: { register: vi.fn() } } as unknown as Host
  setup(host)
  const page = register.mock.calls[0][0]
  const Page = page.render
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
          <Page commands={commands} panelSide="left" tabId="one" />
        </Activity>,
      )
    })
  const dispose = () => {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
  return { container, page, call, show, active: () => active, dispose }
}

it('keeps the result, restores the file command and clears the drag highlight', async () => {
  const { container, page, call, show, active, dispose } = mount()
  try {
    expect(page.resumable).toBe(true)
    await show('visible')
    const file = { name: 'invoice.pdf', arrayBuffer: async () => new ArrayBuffer(1) }
    const input = container.querySelector('input')!
    Object.defineProperty(input, 'files', { value: [file] })
    await act(async () => {
      input.dispatchEvent(new Event('change', { bubbles: true }))
    })
    expect(container.textContent).toContain('a raster page')
    const zone = container.querySelector('.pdf-ui__drop')!
    act(() => {
      zone.dispatchEvent(new Event('dragover', { bubbles: true }))
    })
    expect(zone.classList.contains('pdf-ui__drop--over')).toBe(true)
    await show('hidden')
    expect(active()).toBe(0)
    await show('visible')
    expect(active()).toBe(1)
    expect(zone.classList.contains('pdf-ui__drop--over')).toBe(false)
    expect(container.textContent).toContain('invoice.pdf')
    expect(container.textContent).toContain('a raster page')
    expect(call).toHaveBeenCalledTimes(1)
  } finally {
    dispose()
  }
})

it('shows the last dropped file when an earlier read finishes after returning', async () => {
  const { container, show, dispose } = mount()
  const drop = (name: string, arrayBuffer: () => Promise<ArrayBuffer>) =>
    act(async () => {
      const event = new Event('drop', { bubbles: true })
      Object.defineProperty(event, 'dataTransfer', { value: { files: [{ name, arrayBuffer }] } })
      container.querySelector('.pdf-ui__drop')!.dispatchEvent(event)
    })
  try {
    await show('visible')
    let finish!: (buffer: ArrayBuffer) => void
    const first = new Promise<ArrayBuffer>((resolve) => {
      finish = resolve
    })
    await drop('first.pdf', () => first)
    await show('hidden')
    await show('visible')
    await drop('second.pdf', async () => new ArrayBuffer(1))
    expect(container.textContent).toContain('second.pdf')
    await act(async () => finish(new ArrayBuffer(1)))
    expect(container.textContent).toContain('second.pdf')
    expect(container.textContent).not.toContain('first.pdf')
  } finally {
    dispose()
  }
})
