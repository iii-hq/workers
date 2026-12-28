// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const config = vi.hoisted(() => ({ read: vi.fn(), write: vi.fn() }))
vi.mock('@/lib/console-config', () => ({
  fetchConsoleConfigValue: config.read,
  setConsoleConfigValue: config.write,
}))

// jsdom opens no list, so the row's own handler is called.
vi.mock('@/components/shadcn/select', () => ({
  Select: ({
    value,
    items,
    onValueChange,
    children,
  }: {
    value: string
    items: { value: string; label: string }[]
    onValueChange: (value: string) => void
    children: ReactNode
  }) => {
    save = onValueChange
    label = items.find((item) => item.value === value)?.label
    return children
  },
  SelectTrigger: (props: { 'aria-label': string }) => (
    <button type="button" aria-label={props['aria-label']} />
  ),
  SelectContent: () => null,
  SelectItem: () => null,
  SelectValue: () => null,
}))

import { generalSearchFields } from '../lib/general-settings-index'
import { AskProjectRow } from './AskProjectRow'

let root: Root
let save: (value: string) => void
let label: string | undefined
const mount = async () => {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <AskProjectRow />
      </QueryClientProvider>,
    ),
  )
  await settle()
}
const settle = () => act(async () => new Promise((done) => setTimeout(done, 5)))
const alert = () => document.querySelector('[role="alert"]')?.textContent
const control = () => document.querySelector('[aria-label="Ask which project"]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  config.write.mockReset().mockResolvedValue(undefined)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('asks by default and saves the choice beside the other settings', async () => {
  let stored: Record<string, unknown> = { http_port: 3113 }
  config.read.mockImplementation(async () => stored)
  config.write.mockImplementation(async (value) => {
    stored = value
  })
  await mount()
  expect(label).toBe('When there are several')
  await act(async () => save('last'))
  await settle()
  expect(stored).toEqual({ http_port: 3113, newChat: { project: 'last' } })
  expect(label).toBe('Never, use the last project')
  expect(alert()).toBeUndefined()
})

it('goes back and says so when it was not saved, until a try works', async () => {
  let stored: Record<string, unknown> = {}
  config.read.mockImplementation(async () => stored)
  config.write.mockRejectedValueOnce(new Error('read only'))
  config.write.mockImplementation(async (value) => {
    stored = value
  })
  await mount()
  await act(async () => save('last'))
  await settle()
  expect(label).toBe('When there are several')
  expect(alert()).toBe('Not saved. Try again.')
  await act(async () => save('last'))
  await settle()
  expect(label).toBe('Never, use the last project')
  expect(alert()).toBeUndefined()
})

it('says so too when nothing answers any more', async () => {
  config.read.mockResolvedValueOnce({})
  config.read.mockRejectedValue(new Error('offline'))
  await mount()
  await act(async () => save('last'))
  await settle()
  expect(label).toBe('When there are several')
  expect(alert()).toBe('Not saved. Try again.')
})

it('is not shown where it cannot be saved, and is found in the search', async () => {
  config.read.mockResolvedValue(null)
  await mount()
  expect(control()).toBeNull()
  expect(
    generalSearchFields(false).some((f) => f.label === 'Ask which project'),
  ).toBe(true)
})
