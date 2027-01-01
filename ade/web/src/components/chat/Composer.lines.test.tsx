// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Composer } from './Composer'

let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const render = (props: Partial<ComponentProps<typeof Composer>>) =>
  act(async () =>
    root.render(
      <Composer
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
        {...props}
      />,
    ),
  )

const button = (label: string) =>
  [...document.querySelectorAll('button')].find(
    (el) =>
      el.getAttribute('aria-label') === label ||
      el.textContent?.trim() === label,
  )
const field = () =>
  document.querySelector('[contenteditable="true"]')?.textContent

it('says a queued message is being edited, and Cancel puts it back as it was', async () => {
  const onReleaseQueued = vi.fn()
  const onEditQueued = vi.fn()
  const queue = {
    queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
    onReleaseQueued,
    onEditQueued,
  }
  await render(queue)
  expect(document.querySelector('[data-editing-queued]')).toBeNull()

  // A turn runs, and still the button saves: it never turns into Stop.
  await render({
    ...queue,
    isStreaming: true,
    queueWhileStreaming: true,
    editQueuedRequest: { id: 'q1', nonce: 1 },
  })
  expect(field()).toBe('the queued one')
  expect(
    document.querySelector('[data-editing-queued]')?.textContent,
  ).toContain('Editing the queued message')
  expect(button('save queued message')).toBeDefined()

  await act(async () => button('Cancel')?.click())
  expect(onReleaseQueued).toHaveBeenCalledExactlyOnceWith('q1')
  expect(onEditQueued).not.toHaveBeenCalled()
  expect(field()).toBe('')
  expect(document.querySelector('[data-editing-queued]')).toBeNull()
})

it('shows each file over the text, and its × takes it out of both', async () => {
  const onAttachmentsChange = vi.fn()
  await render({
    initialText: 'Read this',
    initialAttachments: [
      { id: 'a1', name: 'failures.csv', type: 'text/csv', size: 1200 },
    ],
    onAttachmentsChange,
  })
  const remove = button('remove failures.csv')
  expect(remove).toBeDefined()
  await act(async () => remove?.click())
  expect(onAttachmentsChange.mock.lastCall?.[0]).toEqual([])
  expect(document.body.textContent).not.toContain('failures.csv')
  expect(field()).toContain('Read this')
})

it('asks for what an imported chat lacks in the place of the field', async () => {
  await render({
    initialText: 'kept for later',
    setupNote: 'Choose an ADE model and working directory.',
  })
  const setup = document.querySelector(
    '[aria-label="Continue this conversation"]',
  )
  expect(setup?.textContent).toContain('Choose an ADE model')
  expect(setup?.textContent).toContain('Model')
  const editor = document.querySelector('[contenteditable="true"]')
  expect(editor?.closest('[hidden]')).not.toBeNull()

  await render({ initialText: 'kept for later' })
  expect(
    document.querySelector('[contenteditable="true"]')?.closest('[hidden]'),
  ).toBeNull()
  expect(field()).toBe('kept for later')
})
