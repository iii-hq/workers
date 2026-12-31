// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, vi } from 'vitest'
import {
  type AskedAgain,
  askedAgain,
  type FirstMessage,
  rememberAsked,
  schedulePrompt,
  useAllAsked,
} from './asked-again'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
beforeEach(() => localStorage.clear())

const DAY = 86_400_000
const NOON = new Date(2026, 11, 21, 12).getTime()
const on = (day: number, text: string, more: Partial<FirstMessage> = {}) =>
  rememberAsked(
    { text, folder: '/work/shop', typed: true, withFiles: false, ...more },
    NOON + day * DAY,
  )
/** What the page would offer that day, read from the store. */
async function offers(day = 3, folder: string | null = '/work/shop') {
  let all: AskedAgain[] = []
  function Reader() {
    all = askedAgain(useAllAsked(), folder, NOON + day * DAY)
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Reader />))
  await act(async () => root.unmount())
  return all
}
const offered = async (...of: Parameters<typeof offers>) =>
  (await offers(...of)).map(({ words, days }) => `${days} ${words}`)
const stored = () => localStorage.getItem('iii-asked-again') ?? ''

it('offers what was asked on three days, however it was written', async () => {
  on(0, 'Sum up the open invoices.')
  on(0, 'Sum up the open invoices.')
  on(1, 'sum up  the open invoices')
  expect(await offered()).toEqual([])
  // Until then the words themselves are kept nowhere.
  expect(stored()).not.toBe('')
  expect(stored()).not.toContain('invoices')
  on(3, 'Sum up the open invoices!')
  expect(await offered()).toEqual(['3 Sum up the open invoices!'])
})

it('offers it in its own project only', async () => {
  for (const day of [0, 1, 2]) on(day, 'Check that the tests pass')
  expect(await offered(3, '/work/site')).toEqual([])
  expect(await offered(3, null)).toEqual([])
  expect(await offered()).toHaveLength(1)
  expect(stored()).not.toContain('/work')
})

it('guesses nothing: other words are another request', async () => {
  on(0, 'Sum up the open invoices')
  on(1, 'Sum up the open invoices of May')
  on(2, 'Sum up all open invoices')
  expect(await offered()).toEqual([])
})

it('keeps nothing that was not typed, was about files, or is no request', async () => {
  for (const day of [0, 1, 2]) {
    on(day, 'Review my current changes', { typed: false })
    on(day, 'Sum up this invoice', { withFiles: true })
    on(day, 'Go on, yes!')
    on(day, '/review the last commit')
    on(day, 'x'.repeat(301))
  }
  expect(stored()).toBe('')
})

it('stops once a schedule was asked for, whatever was added to it', async () => {
  const words = 'Check that the backup ran'
  for (const day of [0, 1, 2]) on(day, words)
  // The offer was clicked and the box emptied again: the usual words, no schedule.
  on(2, words)
  on(2, `${words} and tell me`)
  on(2, schedulePrompt(words), { folder: '/work/site' })
  expect(await offered()).toEqual([`3 ${words}`])

  on(2, `${schedulePrompt(words)}, every Monday at 9`, { typed: false })
  expect(await offered()).toEqual([])
  expect(stored()).not.toContain('backup')
  on(3, words)
  expect(await offered(4)).toEqual([])
})

it('forgets what is long ago, also when nothing new is sent', async () => {
  for (const day of [0, 1, 2]) on(day, 'Tidy up my downloads')
  expect(await offered(61)).toHaveLength(1)
  expect(await offered(62)).toEqual([])
  on(70, 'Something else entirely')
  expect(stored()).not.toContain('downloads')
})

it('reads a damaged store as an empty one', async () => {
  for (const raw of [
    '{"a":{"folder":1},"b":null',
    '{"a":{"folder":1},"b":null}',
  ]) {
    localStorage.setItem('iii-asked-again', raw)
    expect(await offered()).toEqual([])
  }
})
