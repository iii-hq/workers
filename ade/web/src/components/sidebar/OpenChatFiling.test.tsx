// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import type { Conversation } from '@/types/chat'
import type { PageCommand } from '@/types/injectable-ui'
import { chat } from './archive-list-kit'
import { OpenChatFiling } from './OpenChatFiling'

/* The archive key while the list is out of sight, on a chat that waits. */

let root: Root
let registered: readonly PageCommand[]
const put = vi.fn()
const commands = {
  register: (given: readonly PageCommand[]) => {
    registered = given
    return () => {}
  },
}
const waiting = chat('Alpha', { needsYou: 'question' })

function show(over: {
  open?: string
  listed?: Conversation[]
  archived?: Conversation[]
}) {
  const archive: ArchivedConversations = {
    available: true,
    chats: over.archived ?? [],
    below: [],
    hasMore: false,
    loading: false,
    failed: false,
    load: () => {},
    set: async () => null,
    bringBack: async () => [],
  }
  return act(async () =>
    root.render(
      <OpenChatFiling
        commands={commands}
        openId={over.open ?? 'Alpha'}
        conversations={over.listed ?? [waiting, chat('Beta')]}
        archive={archive}
        filed={new Set()}
        pinned={new Set()}
        undoable={{ pin: vi.fn(), archive: put }}
      />,
    ),
  )
}
const key = () =>
  act(async () => registered.find(({ id }) => id === 'archive')?.run())
const confirm = () =>
  act(async () => {
    const dialog = document.querySelector('[role="alertdialog"]')
    const yes = [...(dialog?.querySelectorAll('button') ?? [])].find(
      (b) => b.textContent === 'Archive',
    )
    if (!yes) throw new Error('nothing was asked')
    yes.click()
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  put.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => act(() => root.unmount()))

it('archives a waiting chat once the person says yes', async () => {
  await show({})
  await key()
  expect(put).not.toHaveBeenCalled()
  await confirm()
  expect(put).toHaveBeenCalledExactlyOnceWith('Alpha', expect.any(Function))
})

// Prevents: the yes bringing back what another device has just archived.
it('leaves a chat archived that another device archived meanwhile', async () => {
  await show({})
  await key()
  await show({ listed: [chat('Beta')], archived: [waiting] })
  await confirm()
  expect(put).not.toHaveBeenCalled()
})

it('leaves one that went on working meanwhile', async () => {
  await show({})
  await key()
  await show({ listed: [chat('Alpha', { status: 'working' })] })
  await confirm()
  expect(put).not.toHaveBeenCalled()
})
