// @vitest-environment jsdom

import type { Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { serveLanguageFiles } from '@/test/language-files'

let place: HTMLElement
let root: Root
let act: typeof import('react').act
/** Everything the page has said, one after the other. */
let said: string[]

beforeEach(async () => {
  // A page of its own: the language is read once, when it starts.
  vi.resetModules()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  place = document.body.appendChild(document.createElement('div'))
  act = (await import('react')).act
  root = (await import('react-dom/client')).createRoot(place)
  said = []
})
afterEach(async () => {
  await act(async () => root.unmount())
  place.remove()
  localStorage.clear()
  vi.doUnmock('./TranslatedGeneralTab')
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

async function open() {
  const { GeneralTab } = await import('./GeneralTab')
  const { TooltipProvider } = await import('@/components/shadcn/tooltip')
  const { QueryClient, QueryClientProvider } = await import(
    '@tanstack/react-query'
  )
  const watch = new MutationObserver(() => said.push(place.textContent ?? ''))
  watch.observe(place, { childList: true, subtree: true, characterData: true })
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <GeneralTab theme="system" onThemeChange={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
  const early = place.querySelector('[role="status"]')?.ariaLabel
  // React shows what has loaded when an `act` ends.
  await vi.waitFor(async () => {
    await act(async () => {})
    expect(place.querySelector('h2, h3, [role="alert"]')).toBeTruthy()
  }, 5_000)
  watch.disconnect()
  return early
}

it('comes in the chosen language, and never in English first', async () => {
  serveLanguageFiles()
  localStorage.setItem('iii-language', 'de')
  // Here its code comes from many files, which can take a while.
  await import('./TranslatedGeneralTab')
  expect(await open()).toBe('Loading the General settings')
  expect(place.textContent).toContain('Benachrichtigungen')
  expect(said.length).toBeGreaterThan(0)
  expect(said.filter((text) => text.includes('Notifications'))).toEqual([])
}, 60_000)

it('says so when it couldn’t be loaded', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  vi.doMock('./TranslatedGeneralTab', () => {
    throw new Error('gone')
  })
  await open()
  expect(place.querySelector('[role="alert"]')?.textContent).toContain(
    'Could not load the General settings',
  )
}, 15_000)
