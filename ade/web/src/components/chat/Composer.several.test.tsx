// @vitest-environment jsdom
import { act, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { emptyConversation } from '@/hooks/use-conversations'
import { composerRefills } from '@/lib/composer-refills'
import { askSeveral } from '@/lib/several-models'
import type { BackgroundDeps } from '@/lib/start-in-background'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'

afterEach(() => {
  document.body.innerHTML = ''
})

it('has the message back once, with its file, when several can’t start', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const file: Attachment = {
    id: 'f1',
    name: 'plan.txt',
    size: 4,
    type: 'text/plain',
    file: new File(['plan'], 'plan.txt', { type: 'text/plain' }),
  }
  // The chat's draft, as the page keeps it for this box.
  const draft: { text?: string; files?: Attachment[] } = {
    text: 'fix the build',
    files: [file],
  }
  const chats = {
    getDraftText: () => draft.text,
    setDraftText: (_id: string, text: string) => {
      draft.text = text
    },
    getDraftAttachments: () => draft.files,
    setDraftAttachments: (_id: string, files: Attachment[]) => {
      draft.files = files
    },
  }
  const chat = { ...emptyConversation('a::one', 'high'), noProject: true }
  const choice = { harness: 'iii', thinkingLevel: 'high' }
  /** As in the chat: words put back into the draft open a fresh box on it. */
  function Box() {
    const [opened, open] = useState(0)
    useEffect(() => {
      composerRefills.set(chat.id, new Set([() => open((nth) => nth + 1)]))
      return () => void composerRefills.delete(chat.id)
    }, [])
    return (
      <Composer
        key={opened}
        model="a::one"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        initialText={draft.text}
        initialAttachments={draft.files}
        onTextChange={(text) => {
          draft.text = text
        }}
        onAttachmentsChange={(files) => {
          draft.files = files
        }}
        onSubmit={(message) =>
          void askSeveral(
            message,
            chat,
            [
              { ...choice, model: 'a::one' },
              { ...choice, model: 'b::two' },
            ],
            () => true,
            { chats, keepsOptions: () => false } as unknown as BackgroundDeps,
          )
        }
      />
    )
  }
  const root = createRoot(
    document.body.appendChild(document.createElement('div')),
  )
  await act(async () => root.render(<Box />))
  await act(async () => {
    document.querySelector<HTMLElement>('[aria-label="send message"]')?.click()
  })
  expect(draft.text).toBe('fix the build')
  expect(draft.files).toHaveLength(1)
  const box = document.querySelector('[contenteditable="true"]')
  expect(box?.textContent).toContain('fix the build')
  await act(async () => root.unmount())
})
