// @vitest-environment jsdom
import type { Host, PageRegistration, PaletteSource } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from '../page'

vi.mock('../src/page/memory-data', () => {
  throw new Error('Palette searches only need the list readers')
})

it('searches banks and memories before loading the page on first open', async () => {
  const sources = new Map<string, PaletteSource>()
  let page!: PageRegistration
  const importModule = vi.fn(async () => ({ default: () => <span>Bank workspace</span> }))
  const host = {
    components: { PageShell: 'div', PageHeader: () => null },
    importModule,
    pages: {
      register(entry: PageRegistration) {
        page = entry
      },
    },
    palette: { registerSource: (source: PaletteSource) => sources.set(source.id, source) },
    iii: {
      call: async (fn: string) => {
        if (fn === 'memory::bank::list') return { banks: [{ name: 'main' }] }
        if (fn === 'memory::list') return { memories: [{ id: 'a', text: 'note', created_at: 1, updated_at: 1 }] }
        throw Error(fn)
      },
    },
  } as unknown as Host
  setup(host)
  const context = { signal: new AbortController().signal, conversationId: null, workingDir: null }
  expect(await sources.get('memory-banks')?.search('main', context)).toMatchObject([{ id: 'main' }])
  expect(await sources.get('memories')?.search('note', context)).toMatchObject([{ id: 'main:a' }])
  expect(importModule).not.toHaveBeenCalled()

  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const Page = page.render
  try {
    await act(async () => root.render(<Page panelSide="left" tabId="memory" />))
    expect(importModule).toHaveBeenCalledWith('memory/page-body.js')
    expect(container.textContent).toContain('Bank workspace')
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
