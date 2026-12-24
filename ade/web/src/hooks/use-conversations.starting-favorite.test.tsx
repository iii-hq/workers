// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { savePinnedModels } from '@/lib/pinned-models'
import { saveLastModel } from '@/lib/storage'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

let api: ConversationsApi
let root: Root

function Probe({ catalog }: { catalog?: string[] }) {
  api = useConversations(catalog, catalog !== undefined, false)
  return null
}
const show = (catalog?: string[]) =>
  act(async () => root.render(<Probe catalog={catalog} />))
const draft = () => {
  const found = api.conversations.find((c) => c.draft)
  return [found?.model, found?.thinkingLevel]
}

// The router's first model, which nobody chose, and two favorites.
const FIRST = 'here::first'
const AWAY = 'away::one'
const HERE = 'here::two'

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.mocked(getIiiClient).mockRejectedValue(new Error('no engine'))
  localStorage.clear()
  savePinnedModels([
    { id: AWAY, effort: 'high', harness: 'iii' },
    { id: HERE, effort: 'low', harness: 'iii' },
  ])
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  savePinnedModels([])
  vi.unstubAllGlobals()
})

it('starts on the first favorite that is offered, and on the first one once it is back', async () => {
  await show()
  expect(draft()).toEqual([AWAY, 'high'])
  await show([FIRST, HERE])
  expect(draft()).toEqual([HERE, 'low'])
  await show([FIRST, HERE, AWAY])
  expect(draft()).toEqual([AWAY, 'high'])
})

it('leaves a favorite whose provider goes away later too', async () => {
  await show([FIRST, HERE, AWAY])
  expect(draft()).toEqual([AWAY, 'high'])
  await show([FIRST, HERE])
  expect(draft()).toEqual([HERE, 'low'])
})

it('brings the favorite’s effort along unless the agent profile names one', async () => {
  const id = () => api.conversations.find((c) => c.draft)?.id ?? ''
  const profile = { id: 'default', name: 'Default' }
  await show([FIRST, HERE, AWAY])
  await act(async () =>
    api.setAgentProfile(id(), profile, { keepThinkingLevel: true }),
  )
  await show([FIRST, HERE])
  expect(draft()).toEqual([HERE, 'low'])
  await act(async () =>
    api.setAgentProfile(id(), { ...profile, reasoningEffort: 'max' }),
  )
  await show([FIRST, HERE, AWAY])
  expect(draft()).toEqual([AWAY, 'max'])
})

it('falls back to the catalogue when no favorite is offered', async () => {
  await show([FIRST])
  expect(draft()).toEqual([FIRST, 'default'])
})

it('keeps following the last chat once there was one', async () => {
  saveLastModel(FIRST)
  await show([FIRST, HERE])
  expect(draft()[0]).toBe(FIRST)
})
