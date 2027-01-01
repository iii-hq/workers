// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { BUILT_IN_CATALOG } from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import { liveDraftText } from '@/lib/live-drafts'
import { NEW_CHAT_MODEL_FN } from '@/lib/new-chats'
import { loadLastModel, saveActiveId, saveLastModel } from '@/lib/storage'
import { loadUnsentChat, unsentText } from '@/lib/unsent-chats'
import type { Conversation } from '@/types/chat'
import { type ConversationsApi, useConversations } from './use-conversations'
import {
  resetNewChatStartForTests,
  useNewChatStart,
} from './use-new-chat-start'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const LAST = 'here::last'
const OPUS = 'claude-code::opus'
const DEFAULT = {
  harness: 'acp-claude',
  model: OPUS,
  options: [
    { id: 'effort', value: 'persistent' },
    { id: 'ultracode', value: true },
  ],
}

let api: ConversationsApi
let asking: boolean
let root: Root
const call = vi.fn()

const SET = { available: true, loaded: true, newChats: { default: DEFAULT } }
type Settings = Parameters<typeof useNewChatStart>[0]['settings']

function Probe({
  stored,
  settings,
}: {
  stored: number
  settings: Omit<Settings, 'newChatsStored'>
}) {
  api = useConversations([LAST, 'here::two'], true, false)
  const chat = api.conversations.find((c) => c.draft)
  asking = useNewChatStart({
    chat:
      chat && chat.seatedBy !== 'picked'
        ? {
            id: chat.id,
            projectId: 'prj_1',
            profile: chat.agentProfile?.id,
            seated: chat.seatedBy === 'default',
            written: unsentText(chat, liveDraftText(chat.id)).trim() !== '',
          }
        : null,
    settings: { ...settings, newChatsStored: stored },
    projects: { available: true, loaded: projectsRead, projects: [] },
    catalog: BUILT_IN_CATALOG,
    seat: api.seatNewChat,
  })
  return null
}
let stored = 0
let projectsRead = true
/** `again`: the harness has stored a change since. */
const show = async (
  again = false,
  settings: Omit<Settings, 'newChatsStored'> = SET,
) => {
  if (again) stored += 1
  await act(async () =>
    root.render(<Probe stored={stored} settings={settings} />),
  )
  await act(async () => {
    for (let i = 0; i < 4; i++) await new Promise((done) => setTimeout(done, 0))
  })
}
const draft = () => api.conversations.find((c) => c.draft) as Conversation

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  resetNewChatStartForTests()
  saveLastModel(LAST)
  call.mockReset().mockResolvedValue({ selection: DEFAULT, source: 'global' })
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('starts on the default in its harness, and does not make it the last model', async () => {
  await show()
  expect(call).toHaveBeenCalledWith(NEW_CHAT_MODEL_FN, { project_id: 'prj_1' })
  expect(draft()).toMatchObject({
    harness: 'acp-claude',
    model: OPUS,
    thinkingLevel: 'persistent',
    modelOptions: [{ id: 'ultracode', value: true }],
    seatedBy: 'default',
  })
  expect(loadLastModel()).toBe(LAST)
})

it('leaves a chat alone whose model the person chose', async () => {
  await show()
  await act(async () => api.setModel(draft().id, 'here::two'))
  await show(true)
  expect(draft()).toMatchObject({ model: 'here::two', seatedBy: 'picked' })
})

it('goes back to the last model when the default is taken away', async () => {
  await show()
  call.mockResolvedValue({ selection: null, source: null, skipped: [] })
  await show(true)
  expect(draft()).toMatchObject({
    harness: 'iii',
    model: LAST,
    thinkingLevel: 'default',
  })
  expect(draft().modelOptions).toBeUndefined()
})

it('keeps the agent profile’s own effort', async () => {
  await show()
  await act(async () =>
    api.setAgentProfile(draft().id, {
      id: 'p',
      name: 'P',
      reasoningEffort: 'low',
    }),
  )
  await show(true)
  expect(draft()).toMatchObject({ model: OPUS, thinkingLevel: 'low' })
})

it('stays on the last model when the harness does not answer', async () => {
  call.mockRejectedValue(new Error('gone'))
  await show()
  expect(draft()).toMatchObject({ model: LAST })
  expect(draft().seatedBy).toBeUndefined()
})

it('leaves nothing of the default to an agent profile with its own model', async () => {
  await show()
  await act(async () =>
    api.setAgentProfile(draft().id, { id: 'p', name: 'P', model: LAST }),
  )
  expect(draft()).toMatchObject({
    harness: 'iii',
    model: LAST,
    thinkingLevel: 'default',
  })
  expect(draft().modelOptions).toBeUndefined()
  expect(draft().seatedBy).toBeUndefined()
})

it('takes the default’s effort again once the profile names none', async () => {
  await show()
  const take = (id: string, reasoningEffort?: string) =>
    act(async () =>
      api.setAgentProfile(draft().id, { id, name: id, reasoningEffort }),
    )
  await take('low', 'low')
  await show()
  expect(draft().thinkingLevel).toBe('low')
  await take('none')
  await show()
  expect(draft().thinkingLevel).toBe('persistent')
})

it('does not run another model fast because the default was', async () => {
  const options = [{ id: 'fastMode', value: true }]
  call.mockResolvedValue({ selection: { ...DEFAULT, options } })
  await show()
  expect(draft().speed).toBe('fast')
  await act(async () => api.setHarness(draft().id, 'iii', LAST, true))
  expect(draft()).toMatchObject({ model: LAST, speed: 'standard' })
})

it('is waited for until the harness has answered, not for good', async () => {
  vi.useFakeTimers()
  let answer!: (value: object) => void
  call.mockReturnValue(new Promise((done) => (answer = done)))
  await act(async () => root.render(<Probe stored={0} settings={SET} />))
  expect(asking).toBe(true)
  await act(async () => vi.advanceTimersByTimeAsync(3000))
  expect(asking).toBe(false)
  await act(async () => answer({ selection: DEFAULT }))
  expect(draft()).toMatchObject({ model: OPUS })
  vi.useRealTimers()
})

it('asks nothing and waits for nothing without a default', async () => {
  await show(false, { ...SET, newChats: { default: null } })
  expect(call).not.toHaveBeenCalled()
  expect(asking).toBe(false)
  expect(draft()).toMatchObject({ model: LAST })
})

it('waits until the settings are read, but not where there are none', async () => {
  await show(false, { available: true, loaded: false, newChats: null })
  expect(asking).toBe(true)
  await show(false, { available: false, loaded: false, newChats: null })
  expect(asking).toBe(false)
})

it('brings a model picked by hand back with the text after a reload', async () => {
  await show()
  await act(async () => api.setModel(draft().id, 'here::two'))
  await act(async () => api.setDraftText(draft().id, 'Half a thought'))
  // Another chat used another one since.
  saveLastModel(LAST)
  await act(async () => root.unmount())
  root = createRoot(document.createElement('div'))
  await show(true)
  expect(draft()).toMatchObject({
    draftText: 'Half a thought',
    model: 'here::two',
    seatedBy: 'picked',
  })
  // Without its text it is a new chat again.
  await act(async () => api.setDraftText(draft().id, ''))
  await act(async () => root.unmount())
  root = createRoot(document.createElement('div'))
  await show(true)
  expect(draft()).toMatchObject({ model: OPUS, seatedBy: 'default' })
})

it('leaves a chat written before there was a default on its model', async () => {
  localStorage.setItem(
    'iii-unsent-chat:old',
    JSON.stringify({
      id: 'old',
      text: 'Half a thought',
      createdAt: 1,
      model: 'here::two',
    }),
  )
  saveActiveId('old')
  await show()
  expect(draft()).toMatchObject({ id: 'old', model: 'here::two' })
})

const reload = async () => {
  await act(async () => root.unmount())
  root = createRoot(document.createElement('div'))
  await show(true)
}

it('keeps the model a chat was written for when the default changes', async () => {
  await show()
  const id = draft().id
  await act(async () => api.setDraftText(id, 'Half a thought'))
  const other = { harness: 'iii', model: 'here::two' }
  call.mockResolvedValue({ selection: other, source: 'global' })
  await show(true)
  expect(draft()).toMatchObject({ id, model: OPUS })
  await reload()
  expect(draft()).toMatchObject({ id, model: OPUS, seatedBy: 'default' })
  // Emptied it is a new chat like any other.
  await act(async () => api.setDraftText(id, ''))
  await show(true)
  expect(draft()).toMatchObject({ model: 'here::two' })
})

it('leaves the default’s options behind with its model, also after a reload', async () => {
  const options = [{ id: 'contextWindow', value: '1m' }]
  call.mockResolvedValue({ selection: { ...DEFAULT, options } })
  await show()
  await act(async () => api.setDraftText(draft().id, 'Half a thought'))
  await reload()
  expect(draft()).toMatchObject({ modelOptions: options })
  await act(async () => api.setModel(draft().id, 'claude-code::sonnet'))
  expect(draft().modelOptions).toBeUndefined()
})

it('brings a harness picked before its models were read back', async () => {
  await show()
  await act(async () => api.setHarness(draft().id, 'acp-codex', null, true))
  await act(async () => api.setDraftText(draft().id, 'Half a thought'))
  await reload()
  expect(draft()).toMatchObject({ harness: 'acp-codex', model: null })
})

it('brings the options picked for an unsent chat back with it', async () => {
  const modelOptions = [{ id: 'contextWindow', value: '1m' }]
  await show()
  await act(async () => api.setModel(draft().id, 'here::two'))
  await act(async () => api.setModelOptions(draft().id, modelOptions))
  await act(async () => api.setDraftText(draft().id, 'Half a thought'))
  await act(async () => root.unmount())
  root = createRoot(document.createElement('div'))
  await show(true)
  expect(draft()).toMatchObject({ model: 'here::two', modelOptions })
})

it('waits for the projects, one of which may have a default of its own', async () => {
  projectsRead = false
  await show(false, { ...SET, newChats: { default: null } })
  expect(asking).toBe(true)
  projectsRead = true
  await show(false, { ...SET, newChats: { default: null } })
  expect(asking).toBe(false)
})

it('does not stay fast on another model after the effort was changed', async () => {
  const options = [{ id: 'fastMode', value: true }]
  call.mockResolvedValue({ selection: { ...DEFAULT, options } })
  await show()
  await act(async () => api.setThinkingLevel(draft().id, 'high'))
  await act(async () => api.setHarness(draft().id, 'iii', LAST, true))
  expect(draft()).toMatchObject({ model: LAST, speed: 'standard' })
})

it('remembers what was picked in each of several drafts', async () => {
  await show()
  const first = draft().id
  await act(async () => api.setDraftText(first, 'One'))
  let second = ''
  await act(async () => {
    second = api.createNew({ text: 'Two' })
  })
  await act(async () => api.setDraftText(second, 'Two'))
  await act(async () => api.setModel(first, 'here::two'))
  expect(loadUnsentChat(first)).toMatchObject({ model: 'here::two' })
  expect(loadUnsentChat(second)).toMatchObject({ text: 'Two' })
  expect(loadUnsentChat(second)?.model).not.toBe('here::two')
})

it('seats a new chat that only holds a notice, as nobody has said anything there', async () => {
  // The harness has not answered yet.
  call.mockResolvedValue(null)
  await show()
  act(() =>
    api.appendMessage(draft().id, {
      id: 'n-1',
      role: 'system',
      content: 'your message was not sent.',
      createdAt: 1,
    }),
  )
  act(() =>
    api.seatNewChat(
      draft().id,
      {
        source: 'global',
        selection: DEFAULT,
      } as never,
      false,
    ),
  )
  expect(draft()).toMatchObject({ model: OPUS, seatedBy: 'default' })
})
