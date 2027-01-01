// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useArrivedModel } from './use-arrived-chat'

type Props = Parameters<typeof useArrivedModel>[0]
const onStart = vi.fn()
let root: Root
let props: Props
let chats = 0

function Chat(now: Props) {
  useArrivedModel(now)
  return null
}
/** What the page knows now; a start it made is in the chat at once. */
const now = async (patch: Partial<Props>) => {
  props = { ...props, ...patch }
  onStart.mockClear()
  await act(async () => root.render(<Chat {...props} />))
  const given = onStart.mock.calls.at(-1)?.[1].model
  if (given) props = { ...props, model: given }
  return given
}
const list = (...ids: string[]) => ids.map((id) => ({ id }))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
  props = {
    id: `came-${++chats}`,
    model: 'mine',
    ready: true,
    options: list('usual', 'mine'),
    startingModel: 'usual',
    onStart,
  }
})
afterEach(() => act(() => root.unmount()))

it('keeps its model, also while the provider is away for a moment', async () => {
  expect(await now({})).toBeUndefined()
  expect(await now({ options: list('usual') })).toBeUndefined()
})

it('waits for the list of its own harness', async () => {
  expect(await now({ ready: false, options: list('usual') })).toBeUndefined()
  expect(await now({ ready: true, options: list('mine') })).toBeUndefined()
})

it('gets the usual one, and its own back when that starts later', async () => {
  expect(await now({ options: list('usual') })).toBe('usual')
  expect(await now({})).toBeUndefined()
  expect(await now({ options: list('usual', 'mine') })).toBe('mine')
  expect(await now({ options: list('usual') })).toBeUndefined()
})

it('never takes back what the person picked meanwhile', async () => {
  expect(await now({ options: list('usual', 'other') })).toBe('usual')
  await now({ model: 'other' })
  expect(await now({ options: list('usual', 'other', 'mine') })).toBeUndefined()
})

it('also when they went back to the usual one', async () => {
  expect(await now({ options: list('usual', 'other') })).toBe('usual')
  await now({ model: 'other' })
  await now({ model: 'usual' })
  expect(await now({ options: list('usual', 'other', 'mine') })).toBeUndefined()
})

it('is not misled by a chat that still shows its own model', async () => {
  expect(await now({ options: list('usual') })).toBe('usual')
  // A second view of the chat, or an older answer of the engine.
  await now({ model: 'mine' })
  await now({ model: 'usual' })
  expect(await now({ options: list('usual', 'mine') })).toBe('mine')
})

it('remembers over a look at another chat', async () => {
  const again = async () => {
    await act(async () => root.unmount())
    root = createRoot(document.createElement('div'))
  }
  expect(await now({})).toBeUndefined()
  await again()
  expect(await now({ options: list('usual') })).toBeUndefined()

  expect(await now({ id: 'second', model: 'mine' })).toBe('usual')
  await again()
  expect(await now({ options: list('usual', 'mine') })).toBe('mine')
})

it('leaves every other chat alone', async () => {
  expect(await now({ id: null, options: list('usual') })).toBeUndefined()
})
