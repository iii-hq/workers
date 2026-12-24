// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  resetFunctionTitlesForTests,
  useFunctionTitle,
} from './function-titles'
import { fetchFunctionsCatalog } from './functions-catalog'

vi.mock('./functions-catalog', () => ({ fetchFunctionsCatalog: vi.fn() }))
const read = vi.mocked(fetchFunctionsCatalog)

let root: Root
let host: HTMLElement
function Row({ id, wanted = true }: { id: string; wanted?: boolean }) {
  return <p>{useFunctionTitle(id, wanted) ?? id}</p>
}
const show = (...rows: React.ReactNode[]) =>
  act(async () => root.render(<>{rows}</>))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetFunctionTitlesForTests()
  read.mockReset()
  read.mockResolvedValue([
    { id: 'cron::skip', description: '', title: 'Skip only the next run' },
    { id: 'cron::plain', description: '' },
  ])
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('shows the published title, with one read for all rows', async () => {
  await show(<Row key="a" id="cron::skip" />, <Row key="b" id="cron::plain" />)
  expect(host.textContent).toBe('Skip only the next runcron::plain')
  await show(<Row key="c" id="cron::plain" />)
  expect(read).toHaveBeenCalledTimes(1)
})

it('reads nothing for a row that has its words', async () => {
  await show(<Row key="a" id="cron::skip" wanted={false} />)
  expect(host.textContent).toBe('cron::skip')
  expect(read).not.toHaveBeenCalled()
})

it('keeps the id when the list cannot be read, and asks again later', async () => {
  read.mockRejectedValueOnce(new Error('offline'))
  await show(<Row key="a" id="cron::skip" />)
  expect(host.textContent).toBe('cron::skip')
  await show(<Row key="b" id="cron::skip" />)
  expect(host.textContent).toBe('Skip only the next run')
})

it('shows no title when two namespaces call the function differently', async () => {
  read.mockResolvedValue([
    { id: 'cron::skip', description: '', title: 'Skip only the next run' },
    { id: 'cron::skip', description: '', title: 'Pause a schedule' },
  ])
  await show(<Row key="a" id="cron::skip" />)
  expect(host.textContent).toBe('cron::skip')
})

it('asks again later for a worker that was not there yet', async () => {
  vi.useFakeTimers({ toFake: ['Date'] })
  read.mockResolvedValueOnce([])
  await show(<Row key="a" id="cron::skip" />)
  await show(<Row key="b" id="cron::skip" />)
  expect(read).toHaveBeenCalledTimes(1)
  vi.setSystemTime(Date.now() + 31_000)
  await show(<Row key="c" id="cron::skip" />)
  expect(host.textContent).toBe('Skip only the next run')
  vi.useRealTimers()
})
