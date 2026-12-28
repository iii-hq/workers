// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { NewChatPlace } from '@/lib/new-chat-places'
import type { Conversation } from '@/types/chat'

const validate = vi.hoisted(() => vi.fn())
vi.mock('@/lib/working-dir', async (original) => ({
  ...(await original<object>()),
  validateWorkspaceDir: validate,
}))

import { usePickedProject } from './use-picked-project'

it('changes nothing any more once its pane is closed', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  let answer = (_result: object) => {}
  validate.mockReturnValue(new Promise((done) => (answer = done)))
  const onWorkingDir = vi.fn()
  const chat = { id: 'c', draft: true, messages: [], workingDir: '/w/link' }
  const place = { id: 'folder:/w/link', name: 'link', folders: ['/w/link'] }
  let pick = (_id: string, _place: NewChatPlace) => {}
  function Probe() {
    pick = usePickedProject({
      chats: [chat as unknown as Conversation],
      projects: [],
      projectsKnown: true,
      onWorkingDir,
      onMoveToProject: vi.fn(),
    }).pick
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => pick('c', place as unknown as NewChatPlace))
  await act(async () => root.unmount())
  // Another pane may have moved the chat by now.
  await act(async () => answer({ ok: true, path: '/w/real' }))
  expect(onWorkingDir).not.toHaveBeenCalled()
  vi.unstubAllGlobals()
})
