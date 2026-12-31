// @vitest-environment jsdom
import { expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { addToDraft, draftFromStart } from './new-chat-draft'

const shot = () => new File(['x'], 'image.png', { type: 'image/png' })

it('tells pasted screenshots of one name apart, in a new chat and in a draft', async () => {
  const started = await draftFromStart({
    text: '',
    files: [shot(), shot()],
    noProject: false,
  })
  expect(started.attachments?.map((a) => a.name)).toEqual([
    'image.png',
    'image-2.png',
  ])

  let kept: Attachment[] = []
  const drafts = {
    getDraftText: () => undefined,
    setDraftText: vi.fn(),
    getDraftAttachments: () => kept,
    setDraftAttachments: (_: string, next: Attachment[]) => {
      kept = next
    },
  }
  await addToDraft('chat', { text: '', files: [shot()] }, drafts)
  await addToDraft('chat', { text: '', files: [shot()] }, drafts)
  expect(kept.map((a) => a.name)).toEqual(['image.png', 'image-2.png'])
})
