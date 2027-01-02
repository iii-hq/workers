// @vitest-environment jsdom

import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import type { ComponentType } from 'react'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { EmptyState } from '@/components/ui/EmptyState'
import { PageHeader, PageShell } from '@/components/ui/PageChrome'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

type Host = Parameters<typeof pageFromModule>[0]
type Props = { host: Host; tabId?: string; workingDir?: string | null }
type Body = { default: ComponentType<Props> }

const body = (text: string): Body => ({
  default: ({ host, workingDir }) => (
    <main>
      {text} in {workingDir} on {host.path}
    </main>
  ),
})

function setup(importModule?: (path: string) => Promise<unknown>) {
  const host = {
    path: 'demo/page.js',
    components: { EmptyState, PageHeader, PageShell },
    importModule,
  } as unknown as Host
  return pageFromModule<Body>(host, 'demo/page-body.js', { title: 'Demo' })
}

const mounted: Array<() => void> = []

function open(Page: ReturnType<typeof setup>) {
  const pane = document.createElement('div')
  document.body.appendChild(pane)
  const root = createRoot(pane)
  const show = (props: { workingDir?: string; onRequestClose?: () => void }) =>
    act(async () =>
      root.render(<Page panelSide="left" tabId="tab" {...props} />),
    )
  const press = (name: string) =>
    act(async () => {
      const button = [...pane.querySelectorAll('button')].find(
        (b) => (b.getAttribute('aria-label') ?? b.textContent) === name,
      )
      if (!button) throw new Error(`no button ${name}: ${pane.textContent}`)
      button.click()
    })
  mounted.push(() => {
    act(() => root.unmount())
    pane.remove()
  })
  return { pane, press, show }
}

beforeEach(() => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
})

afterEach(() => {
  for (const unmount of mounted.splice(0)) unmount()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('pageFromModule', () => {
  it('asks for nothing until the page opens, and once for all its panes', async () => {
    const importModule = vi.fn(async () => body('rows'))
    const Page = setup(importModule)
    expect(importModule).not.toHaveBeenCalled()

    const first = open(Page)
    const second = open(Page)
    await first.show({ workingDir: '/a' })
    await second.show({ workingDir: '/b' })

    expect(importModule.mock.calls).toEqual([['demo/page-body.js']])
    expect(first.pane.textContent).toBe('rows in /a on demo/page.js')
    expect(second.pane.textContent).toBe('rows in /b on demo/page.js')
  })

  it('hands later props to the page without mounting it again', async () => {
    const { pane, show } = open(setup(async () => body('rows')))
    await show({ workingDir: '/a' })
    const main = pane.querySelector('main')
    await show({ workingDir: '/b' })
    expect(main?.textContent).toBe('rows in /b on demo/page.js')
    expect(pane.querySelector('main')).toBe(main)
  })

  it('shows a loaded page in its first render', async () => {
    const Page = setup(async () => body('rows'))
    await open(Page).show({})
    const markup = renderToStaticMarkup(<Page panelSide="left" tabId="tab" />)
    expect(markup).toContain('<main>rows')
  })

  it('has its header and a working ✕ while the body is on its way', async () => {
    const onRequestClose = vi.fn()
    const { pane, press, show } = open(setup(() => new Promise(() => {})))
    await show({ onRequestClose })
    expect(pane.querySelector('h1')?.textContent).toBe('Demo')
    expect(pane.querySelector('[aria-busy="true"]')).not.toBeNull()
    expect(pane.querySelector('[role="alert"]')).toBeNull()
    await press('close panel')
    expect(onRequestClose).toHaveBeenCalledOnce()
  })

  it('says that loading failed, and a new try helps every pane', async () => {
    const importModule = vi
      .fn()
      .mockRejectedValueOnce(new Error('503'))
      .mockResolvedValue(body('rows'))
    const Page = setup(importModule)
    const first = open(Page)
    await first.show({})
    expect(first.pane.querySelector('[role="alert"]')?.textContent).toContain(
      'Demo could not be loaded',
    )
    expect(first.pane.querySelector('h1')?.textContent).toBe('Demo')

    await first.press('Try again')
    const second = open(Page)
    await second.show({})
    expect(importModule).toHaveBeenCalledTimes(2)
    expect(first.pane.querySelector('main')).not.toBeNull()
    expect(second.pane.querySelector('main')).not.toBeNull()
  })

  it('offers a reload once a new try failed too, and only while the ADE answers', async () => {
    // jsdom's own `location.reload` can be neither run nor replaced.
    const reload = vi.fn()
    vi.stubGlobal(
      'window',
      new Proxy(window, {
        get: (target, key) =>
          key === 'location' ? { reload } : Reflect.get(target, key),
      }),
    )
    const fetch = vi.fn().mockRejectedValueOnce(new Error('down'))
    vi.stubGlobal('fetch', fetch)
    const { pane, press, show } = open(
      setup(vi.fn().mockRejectedValue(new Error('404'))),
    )
    await show({})
    expect(pane.textContent).not.toContain('Reload the tab')
    await press('Try again')
    expect(fetch).not.toHaveBeenCalled()

    await press('Reload the tab')
    expect(fetch).toHaveBeenCalledOnce()
    expect(reload).toHaveBeenCalledTimes(0)

    fetch.mockResolvedValueOnce({ ok: true })
    await press('Reload the tab')
    expect(reload).toHaveBeenCalledTimes(1)
    // A sign-in in front of the ADE: only a reload leads there.
    fetch.mockResolvedValueOnce({ ok: false, type: 'opaqueredirect' })
    await press('Reload the tab')
    expect(reload).toHaveBeenCalledTimes(2)
  })

  it('counts a module without a default export as failed', async () => {
    const { pane, show } = open(setup(async () => ({ Page: () => null })))
    await show({})
    expect(pane.textContent).toContain('Demo could not be loaded')
  })

  it('names an ADE that cannot load modules', async () => {
    const { pane, show } = open(setup(undefined))
    await show({})
    expect(pane.textContent).toContain('Demo needs a newer ADE')
    expect(pane.textContent).not.toContain('Try again')
  })
})
