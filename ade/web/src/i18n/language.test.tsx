// @vitest-environment jsdom

import {
  msg,
  part,
  plural,
  T,
  useGT,
  useLocale,
  useMessages,
  Var,
} from 'gt-react'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { serveLanguageFiles } from '@/test/language-files'
import './initialize'
import { LanguageProvider } from './LanguageProvider'
import {
  readLanguagePreference,
  resolveLanguage,
  saveLanguagePreference,
  startLanguage,
  useShownLanguage,
} from './language'

// Texts of the page, whose German is in the language file.
const rows = [{ id: 'bell', label: msg('Completion bell') }]
function Page({ count }: { count: number }) {
  const gt = useGT()
  const m = useMessages()
  const locale = useLocale()
  const lang = useShownLanguage()
  return (
    <main lang={lang} aria-label={gt`Appearance`}>
      <T>Edit limit</T>
      <i>{gt`${plural({ count }, { one: part`${{ count }} tab`, other: part`${{ count }} tabs` })}`}</i>
      {rows.map((row) => (
        <b key={row.id}>{m(row.label)}</b>
      ))}
      <time>
        {new Intl.DateTimeFormat(locale, { month: 'long' }).format(
          new Date(2026, 4, 1),
        )}
      </time>
      <p>
        <T>
          Nobody translated <Var>{count}</Var> of these
        </T>
      </p>
    </main>
  )
}

let place: HTMLElement
let root: Root
let requests: string[]

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  requests = serveLanguageFiles()
  vi.spyOn(XMLHttpRequest.prototype, 'open').mockImplementation((_, url) => {
    requests.push(String(url))
  })
  place = document.createElement('div')
  root = createRoot(place)
  await startLanguage()
  await act(async () =>
    root.render(
      <LanguageProvider>
        <Page count={3} />
      </LanguageProvider>,
    ),
  )
})

afterEach(async () => {
  await choose('en')
  await act(async () => root.unmount())
  localStorage.clear()
  // Whatever the language: only the console's own file was asked for.
  expect(requests.filter((url) => !/^\/src\/.*\/de\.json/.test(url))).toEqual(
    [],
  )
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const choose = (language: 'en' | 'de' | 'system') =>
  act(async () => {
    saveLanguagePreference(language)
    await vi.waitFor(() =>
      expect(place.querySelector('main')?.lang).toBe(
        resolveLanguage(readLanguagePreference()),
      ),
    )
  })

it('says everything in English until somebody chooses', () => {
  expect(place.querySelector('main')?.ariaLabel).toBe('Appearance')
  expect(place.textContent).toBe(
    'Edit limit3 tabsCompletion bellMayNobody translated 3 of these',
  )
})

it('changes at once, and back; what has no German stays English', async () => {
  expect(requests).toEqual([])
  await choose('de')
  expect(document.documentElement.lang).toBe('en')
  expect(place.querySelector('main')?.ariaLabel).toBe('Darstellung')
  expect(place.textContent).toBe(
    'Limit ändern3 TabsFertig-TonMaiNobody translated 3 of these',
  )
  await choose('en')
  expect(place.querySelector('i')?.textContent).toBe('3 tabs')
})

it('takes the first of the browser’s languages it has', () => {
  expect(resolveLanguage('system', ['fr-CH', 'de-AT', 'en-US'])).toBe('de')
  expect(resolveLanguage('system', ['fr', 'pl'])).toBe('en')
  expect(resolveLanguage('en', ['de'])).toBe('en')
  localStorage.setItem('iii-language', 'klingon')
  expect(readLanguagePreference()).toBe('en')
})
