// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { GoBackResult } from '@/lib/backend/types'
import { getAttachment } from '@/lib/sessions/api'
import type { UserMessage } from '@/types/chat'
import {
  EDIT_FROM_HERE,
  EditFromHere,
  GoBackContext,
  useGoBack,
  WentBackLine,
} from './go-back'

vi.mock('@/lib/sessions/api', () => ({ getAttachment: vi.fn() }))

const typed: UserMessage = {
  id: 'e_idem_1',
  role: 'user',
  content: 'Make it blue',
  createdAt: 1,
}
const imported: UserMessage = { ...typed, id: 'import_7' }
const withFile: UserMessage = {
  ...typed,
  attachments: [
    {
      id: 'c1',
      name: 'plan.txt',
      size: 4,
      type: 'text/plain',
      attachmentId: 'a1',
    },
  ],
}

const goBack = vi.fn<NonNullable<ChatBackend['goBack']>>()
const points = vi.fn<NonNullable<ChatBackend['goBackPoints']>>()
const onEdit = vi.fn()
const onNotice = vi.fn()
let root: Root

function Chat(props: {
  message: UserMessage
  more?: UserMessage[]
  older?: boolean
  able?: boolean
  working?: boolean
  waiting?: boolean
}) {
  const messages = [props.message, ...(props.more ?? [])]
  const { value, dialog } = useGoBack({
    backend: { id: 'real', goBack } as unknown as ChatBackend,
    sessionId: 's1',
    able: props.able ?? true,
    working: props.working ?? false,
    waiting: props.waiting ?? false,
    points: props.older ? undefined : points,
    messages,
    onEdit,
    onNotice,
  })
  return (
    <TooltipProvider>
      <GoBackContext.Provider value={value}>
        {messages.map((message) => (
          <div key={message.id} data-entry={message.id}>
            <EditFromHere message={message} />
          </div>
        ))}
        <WentBackLine id="e_back" messages={2} broughtBack={false} leadsBack />
      </GoBackContext.Provider>
      {dialog}
    </TooltipProvider>
  )
}

const edit = () =>
  document.querySelector<HTMLButtonElement>('[data-edit-from-here]')
const named = (name: string) =>
  [...document.querySelectorAll('button')].find((button) =>
    button.textContent?.startsWith(name),
  )
const show = (chat: React.ReactElement) => act(async () => root.render(chat))
const press = (button?: HTMLElement | null) => act(async () => button?.click())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  points.mockResolvedValue([typed.id])
  goBack.mockResolvedValue({ status: 'went' })
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

// Prevents: a chat that goes back at one click, or a message that is gone from the
// chat and not in the composer either.
it('asks first, then brings the message back into the composer', async () => {
  await show(<Chat message={typed} />)
  await press(edit())
  expect(goBack).not.toHaveBeenCalled()
  expect(document.body.textContent).toContain('bring back what came after')
  expect(document.body.textContent).toContain('files stay as they are')
  expect(document.body.textContent).not.toContain('stay paused')
  await press(named('Go back'))
  const place = { beforeEntryId: 'e_idem_1' }
  expect(goBack).toHaveBeenCalledWith('s1', place, expect.any(String))
  expect(onEdit).toHaveBeenCalledWith({ text: 'Make it blue', attachments: [] })
})

// Prevents: the words back in the composer while the chat stayed where it was; and a
// second press after a lost answer that goes back twice.
it('stays open with the reason when the chat can not go back', async () => {
  const refusal: GoBackResult = { status: 'refused', message: 'Stop it first.' }
  goBack.mockResolvedValue(refusal)
  await show(<Chat message={typed} />)
  await press(edit())
  await press(named('Go back'))
  expect(document.body.textContent).toContain('Stop it first.')
  expect(onEdit).not.toHaveBeenCalled()
  goBack.mockResolvedValue({ status: 'went' })
  await press(named('Retry'))
  expect(goBack.mock.calls[1]).toEqual(goBack.mock.calls[0])
  expect(onEdit).toHaveBeenCalledTimes(1)
})

// Prevents: a message that returns without its file, or one whose file is taken out
// of the way that was left when the person removes it from the composer.
it('brings the files along as new ones, or changes nothing', async () => {
  vi.mocked(getAttachment).mockRejectedValue(new Error('gone'))
  await show(<Chat message={withFile} />)
  await press(edit())
  await press(named('Go back'))
  expect(document.body.textContent).toContain('“plan.txt” can')
  expect(goBack).not.toHaveBeenCalled()

  vi.mocked(getAttachment).mockResolvedValue({
    attachment: { mime: 'text/plain' },
    data: btoa('plan'),
  } as never)
  await press(named('Retry'))
  // The bytes are read before anything changes, which takes a moment.
  await act(async () => vi.waitFor(() => expect(onEdit).toHaveBeenCalled()))
  const [{ attachments }] = onEdit.mock.calls[0]
  expect(attachments).toHaveLength(1)
  expect(attachments[0]).toMatchObject({ name: 'plan.txt' })
  expect(attachments[0].file.size).toBe(4)
  expect(attachments[0].attachmentId).toBeUndefined()
  expect(attachments[0].id).not.toBe('c1')
})

// Prevents: a person who is told that a file is gone, when it is only too large for one
// answer of the store.
it('says that a file is too large to come along', async () => {
  vi.mocked(getAttachment).mockRejectedValue(new Error('too large'))
  const [file] = withFile.attachments ?? []
  const large = { ...withFile, attachments: [{ ...file, size: 48 * 2 ** 20 }] }
  await show(<Chat message={large} />)
  await press(edit())
  await press(named('Go back'))
  expect(document.body.textContent).toContain('“plan.txt” is too large')
  expect(goBack).not.toHaveBeenCalled()
})

it('asks once for a batch and shows only the pencils the harness names', async () => {
  let answer!: (ids: string[]) => void
  points.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve
    }),
  )
  const pending = { ...typed, id: 'next', optimistic: true }
  await show(<Chat message={typed} more={[imported, pending]} />)
  expect(edit()).toBeNull()
  expect(points).toHaveBeenCalledWith('s1', [typed.id, imported.id])
  await show(<Chat message={typed} more={[imported]} />)
  expect(points).toHaveBeenCalledTimes(1)
  await act(async () => answer([imported.id]))
  expect(document.querySelectorAll('[data-edit-from-here]')).toHaveLength(1)
  expect(edit()?.closest('[data-entry]')?.getAttribute('data-entry')).toBe(
    imported.id,
  )
  expect(edit()?.hasAttribute('data-last')).toBe(true)

  points.mockResolvedValueOnce([])
  await show(
    <Chat message={typed} more={[imported, { ...typed, id: 'next' }]} />,
  )
  expect(points).toHaveBeenLastCalledWith('s1', ['next'])
  await show(<Chat message={typed} more={[imported]} />)
  expect(points).toHaveBeenCalledTimes(2)
  await press(edit())
  await press(named('Go back'))
  expect(goBack).toHaveBeenCalledWith(
    's1',
    { beforeEntryId: imported.id },
    expect.any(String),
  )
})

it('remembers both answers when the chat opens again', async () => {
  const client = new QueryClient()
  const chat = (
    <QueryClientProvider client={client}>
      <Chat message={typed} more={[imported]} />
    </QueryClientProvider>
  )
  await show(chat)
  await show(<div />)
  await show(chat)
  expect(points).toHaveBeenCalledTimes(1)
  expect(edit()?.closest('[data-entry]')?.getAttribute('data-entry')).toBe(
    typed.id,
  )
  client.clear()
})

it('keeps each batch within the limit', async () => {
  points.mockResolvedValue([])
  const more = Array.from({ length: 500 }, (_, i) => ({
    ...typed,
    id: String(i),
  }))
  await show(<Chat message={typed} more={more} />)
  expect(points.mock.calls.map(([, ids]) => ids.length)).toEqual([500, 1])
})

it('has no pencil without an answer, but can still bring a part back', async () => {
  await show(<Chat message={typed} older />)
  expect(points).not.toHaveBeenCalled()
  expect(edit()).toBeNull()
  expect(named('Show what came after')).toBeDefined()
  points.mockRejectedValueOnce(new Error('unavailable'))
  await show(<Chat message={typed} />)
  expect(edit()).toBeNull()
  // One call that failed doesn't take the pencil away for good.
  await show(<Chat message={typed} more={[imported]} />)
  expect(points).toHaveBeenLastCalledWith('s1', [typed.id, imported.id])
  expect(edit()).not.toBeNull()
})

it('is there only where it works, and says why not now', async () => {
  await show(<Chat message={typed} able={false} />)
  expect(edit()).toBeNull()
  expect(document.body.textContent).toBe('You went back here')
  expect(points).not.toHaveBeenCalled()

  await show(<Chat message={typed} working />)
  expect(edit()?.getAttribute('aria-label')).toBe(
    `${EDIT_FROM_HERE}. Stop the turn first.`,
  )
  await press(edit())
  expect(named('Go back')).toBeUndefined()
  expect(named('Show what came after')?.disabled).toBe(true)
})

it('says that waiting messages stay paused, where some wait', async () => {
  await show(<Chat message={typed} waiting />)
  await press(edit())
  expect(document.body.textContent).toContain('messages that wait stay paused')
})

it('brings back what came after with one press', async () => {
  await show(<Chat message={typed} />)
  await press(named('Show what came after (2 messages)'))
  const place = { markerId: 'e_back' }
  expect(goBack).toHaveBeenCalledWith('s1', place, expect.any(String))
  expect(onNotice).not.toHaveBeenCalled()
})
