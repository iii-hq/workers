// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setChatWindowSessionForTests } from './chat-window-identity'
import { Markdown } from './markdown'
import { setMentionSessionOpener } from './mentions/open-session'
import { setMentionRuntime } from './mentions/runtime'
import { clearChatMessageFocus, getChatMessageFocus } from './trace-links'

vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: () => new Promise(() => {}),
}))

let container: HTMLDivElement
let root: Root
let offOpener = () => {}
const opened = vi.fn()
const get = vi.fn(async (_provider: unknown, id: string) => ({
  id,
  label: 'Lighthouse notes',
  open: { session: id },
}))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.history.replaceState(null, '', '/#/')
  setMentionRuntime({
    listProviders: async () => [
      {
        v: 1,
        name: 'session',
        label: 'Chats',
        search: 'session::mention::search',
        getFunctionId: 'session::mention::get',
      },
    ],
    search: async () => [],
    get,
  })
  setChatWindowSessionForTests(null)
  offOpener = setMentionSessionOpener(opened)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  offOpener()
  opened.mockReset()
  get.mockClear()
  setChatWindowSessionForTests()
  const left = getChatMessageFocus()
  if (left) clearChatMessageFocus(left.id)
  vi.unstubAllGlobals()
})

async function pill(markdown: string) {
  await act(async () => root.render(<Markdown>{markdown}</Markdown>))
  return container.querySelector<HTMLElement>('[data-worker-mention="session"]')
}
const here = () => window.location.origin

it('draws an address of a chat as the chat, and a click opens it', async () => {
  const chat = await pill(`See ${here()}/#/chat/s_1.`)
  expect(chat?.textContent).toBe('Lighthouse notes')
  await act(async () => chat?.click())
  expect(opened).toHaveBeenCalledWith('s_1')
  expect(getChatMessageFocus()).toBeUndefined()
})

it('goes to the message an address names', async () => {
  const chat = await pill(`\`${here()}/#/chat/s_1?message=e_2\``)
  expect(chat?.textContent).toBe('Lighthouse notesmessage')
  await act(async () => chat?.click())
  expect(opened).toHaveBeenCalledWith('s_1')
  expect(getChatMessageFocus()).toMatchObject({
    sessionId: 's_1',
    entryId: 'e_2',
  })
})

it("keeps a link's own words, and opens it here too", async () => {
  expect(await pill(`[the storm](${here()}/#/chat/s_1?message=e_2)`)).toBeNull()
  const link = container.querySelector('a')
  expect(link?.textContent).toBe('the storm')
  const click = new MouseEvent('click', { bubbles: true, cancelable: true })
  await act(async () => link?.dispatchEvent(click))
  expect(click.defaultPrevented).toBe(true)
  expect(opened).toHaveBeenCalledWith('s_1')
  expect(getChatMessageFocus()).toMatchObject({ entryId: 'e_2' })
})

// Prevents: a dead chip where a working address was.
it('stays a link while the chat cannot be looked up', async () => {
  get.mockRejectedValueOnce(new Error('down'))
  expect(await pill(`${here()}/#/chat/s_1`)).toBeNull()
  await act(async () => container.querySelector('a')?.click())
  expect(opened).toHaveBeenCalledWith('s_1')
})

// Prevents: a look-up for every letter of an id that is being written.
it('looks nothing up while the reply is being written', async () => {
  await act(async () =>
    root.render(<Markdown streaming>{`${here()}/#/chat/s_1`}</Markdown>),
  )
  expect(get).not.toHaveBeenCalled()
  expect(container.querySelector('a')).not.toBeNull()
})

it('leaves other addresses alone', async () => {
  expect(await pill('https://elsewhere.example/#/chat/s_1')).toBeNull()
  expect(await pill(`${here()}/#/traces`)).toBeNull()
  expect(container.querySelector('a')).not.toBeNull()
})
