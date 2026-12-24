// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const config = vi.hoisted(() => ({ read: vi.fn(), write: vi.fn() }))
vi.mock('@/lib/console-config', () => ({
  fetchConsoleConfigValue: config.read,
  setConsoleConfigValue: config.write,
}))

import { useNewChatProject } from '@/hooks/use-new-chat-project'
import { generalSearchFields } from '../lib/general-settings-index'
import { AskProjectRow } from './AskProjectRow'

let root: Root
let save: ReturnType<typeof useNewChatProject>['save']
function Saver() {
  save = useNewChatProject().save
  return null
}
const mount = async () => {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <AskProjectRow />
        <Saver />
      </QueryClientProvider>,
    ),
  )
  await act(async () => new Promise((done) => setTimeout(done, 0)))
}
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
  expect(control()?.textContent).toContain('When there are several')
  await act(async () => save('last'))
  await act(async () => new Promise((done) => setTimeout(done, 0)))
  expect(stored).toEqual({ http_port: 3113, newChat: { project: 'last' } })
  expect(control()?.textContent).toContain('Never, take the last one')
})

it('goes back when it could not be saved', async () => {
  config.read.mockResolvedValue({})
  config.write.mockRejectedValue(new Error('read only'))
  await mount()
  await act(async () => save('last'))
  await act(async () => new Promise((done) => setTimeout(done, 0)))
  expect(control()?.textContent).toContain('When there are several')
})

it('is not shown where it cannot be saved, and is found in the search', async () => {
  config.read.mockResolvedValue(null)
  await mount()
  expect(control()).toBeNull()
  expect(
    generalSearchFields(false).some((f) => f.label === 'Ask which project'),
  ).toBe(true)
})
