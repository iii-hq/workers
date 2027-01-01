import { expect, it, vi } from 'vitest'
import type { ComposerHost } from './host'
import { lexicalComposerProps } from './lexical-props'

function host(over: Partial<ComposerHost> = {}): ComposerHost {
  return {
    chat: {
      sessionId: 'chat-1',
      composerId: 'composer-1',
      externalInput: true,
      blocked: false,
      autoFocus: false,
      showSuggestions: false,
    },
    draft: { onTextChange: vi.fn(), onAttachmentsChange: vi.fn() },
    models: {
      selected: 'model-a',
      options: [],
      locked: false,
      onSelect: vi.fn(),
      thinkingLevel: 'high',
      onThinkingLevelChange: vi.fn(),
    },
    commands: {},
    files: {
      folder: { shown: true, pending: false, value: '/a', onChange: vi.fn() },
    },
    send: {
      submit: vi.fn(),
      stop: vi.fn(),
      streaming: false,
      stopping: false,
      queueWhileStreaming: true,
      submitBlocked: false,
      holdSubmit: false,
      heldSends: { current: [] },
      claimDraftSend: () => undefined,
    },
    onBrowseQueued: vi.fn(),
    options: {
      permissions: {
        shown: true,
        mode: 'manual',
        loading: false,
        onChange: vi.fn(),
      },
      memory: { shown: false, bank: null, onChange: vi.fn() },
    },
    workers: {},
    ...over,
  }
}

it('addresses the composer and its stored files by the same chat', () => {
  const props = lexicalComposerProps(host())
  expect(props.sessionId).toBe('chat-1')
  expect(props.attachmentSessionId).toBe('chat-1')
  expect(props.composerId).toBe('composer-1')
})

it('passes the draft and its reports straight through', () => {
  const draft: ComposerHost['draft'] = {
    initialText: 'half a thought with #file(src/a.ts:1-2)',
    initialAttachments: [],
    syncedAttachments: [],
    onTextChange: vi.fn(),
    onAttachmentsChange: vi.fn(),
  }
  const props = lexicalComposerProps(host({ draft }))
  expect(props.initialText).toBe(draft.initialText)
  expect(props.initialAttachments).toBe(draft.initialAttachments)
  expect(props.syncedAttachments).toBe(draft.syncedAttachments)
  expect(props.onTextChange).toBe(draft.onTextChange)
  expect(props.onAttachmentsChange).toBe(draft.onAttachmentsChange)
})

it('offers no queued edit when the backend cannot take a message back', () => {
  const props = lexicalComposerProps(host())
  // `onEditQueued` is what turns on ↑/↓ in the editor.
  expect(props.onEditQueued).toBeUndefined()
  expect(props.queuedForEdit).toBeUndefined()

  const queue: ComposerHost['queue'] = {
    messages: [{ id: 'q1', text: 'next', attachments: [] }],
    onEdit: vi.fn(),
    onReserve: vi.fn(async () => true),
    onRelease: vi.fn(),
    onAbandon: vi.fn(),
  }
  const editable = lexicalComposerProps(host({ queue }))
  expect(editable.queuedForEdit).toBe(queue.messages)
  expect(editable.onEditQueued).toBe(queue.onEdit)
  expect(editable.onReserveQueued).toBe(queue.onReserve)
  expect(editable.onReleaseQueued).toBe(queue.onRelease)
  expect(editable.onAbandonQueued).toBe(queue.onAbandon)
})

it("gives the classic box all of a new chat's row", () => {
  const folder: ComposerHost['files']['folder'] = {
    shown: true,
    pending: false,
    value: '/a',
    onChange: vi.fn(),
    error: "This folder can't be reached.",
    row: true,
    worktree: { on: true, set: vi.fn(), fromRemote: true },
    request: { seq: 1, part: 'branch' },
    inRow: true,
    openInHeadline: vi.fn(),
  }
  const props = lexicalComposerProps(host({ files: { folder } }))
  expect(props).toMatchObject({
    workingDirError: folder.error,
    folderRow: true,
    worktreeChoice: folder.worktree,
    folderRequest: folder.request,
    folderInRow: true,
    openInHeadline: folder.openInHeadline,
  })
})
