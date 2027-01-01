// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  type ConversationsApi,
  useConversations,
} from '@/hooks/use-conversations'
import {
  publishChatDraftSeeds,
  registerChatDraftRetirer,
} from './chat-draft-seeds'
import { loadUnsentChat } from './unsent-chats'

let api: ConversationsApi
let root: Root
function Probe() {
  api = useConversations(undefined, false, false)
  return null
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})

afterEach(() => {
  act(() => root.unmount())
  registerChatDraftRetirer(null)
  publishChatDraftSeeds({})
  vi.unstubAllGlobals()
})

it('forgets an emptied draft, and retires its opening words when carried away', async () => {
  const retire = vi.fn()
  registerChatDraftRetirer(retire)
  publishChatDraftSeeds({ a: { text: 'opening words' } })
  await act(async () => {
    api.restoreDraft('a', { text: 'opening words' })
    api.restoreDraft('b', { text: 'other seed' })
  })
  act(() => {
    api.setDraftText('a', 'words')
    api.setDraftText('b', 'others')
    api.setDraftText('a', '')
  })
  expect(loadUnsentChat('a')).toBeNull()
  expect(retire).not.toHaveBeenCalled()
  act(() => api.setDraftText('a', 'words'))
  expect(loadUnsentChat('a')?.text).toBe('words')
  act(() => api.letGoOfDraft('a', 'words'))
  expect(loadUnsentChat('a')).toBeNull()
  expect(api.getDraftText('a')).toBeUndefined()
  expect(retire).toHaveBeenCalledWith('a')
  expect(loadUnsentChat('b')?.text).toBe('others')
})

it('leaves a newer draft here, even before a change in another tab is heard', () => {
  const id = api.conversations[0].id
  act(() => api.setDraftText(id, 'more'))
  act(() => api.letGoOfDraft(id, 'words'))
  expect(loadUnsentChat(id)?.text).toBe('more')
  localStorage.setItem(
    `iii-unsent-chat:${id}`,
    JSON.stringify({ ...loadUnsentChat(id), text: 'theirs' }),
  )
  act(() => api.letGoOfDraft(id, 'more'))
  expect(loadUnsentChat(id)?.text).toBe('theirs')
})
