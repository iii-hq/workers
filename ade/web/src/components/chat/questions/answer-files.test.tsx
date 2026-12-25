// @vitest-environment jsdom
import { act } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'

/** Files go with an answer the way they go with a message, or it says why not. */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  call: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('../ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('../MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

const images = vi.hoisted(() => ({ expand: vi.fn() }))
vi.mock('@/lib/attachments/index', async (importOriginal) => {
  const real = await importOriginal<{ expandAttachments: () => unknown }>()
  return {
    ...real,
    expandAttachments: (...args: []) =>
      images.expand.getMockImplementation()
        ? images.expand(...args)
        : real.expandAttachments(...args),
  }
})

import { draftKey, writeAnswer } from './answer-drafts'
import {
  advanced,
  answer,
  appended,
  arrives,
  ask,
  button,
  click,
  enter,
  field,
  panels,
  reload,
  rings,
  sent,
  settle,
  settled,
  setUpTestChat,
  show,
  state,
  tree,
  type,
} from './chat-for-tests'

setUpTestChat(mocks)

let refuse = false
const calls = (name: string) =>
  mocks.call.mock.calls.filter(([fn]) => fn === `session::${name}-attachment`)
beforeEach(() => {
  refuse = false
  let stored = 0
  mocks.call.mockReset().mockImplementation(async (fn, payload) => {
    if (fn !== 'session::put-attachment') return null
    if (refuse) throw new Error('the disk is full')
    stored += 1
    const { name, mime } = payload
    const block = {
      type: 'file',
      attachment_id: `a_${stored}`,
      name,
      mime,
      size: 1,
    }
    return { block }
  })
})
const plan = {
  type: 'file',
  attachment_id: 'a_1',
  name: 'plan.txt',
  mime: 'text/plain',
  size: 1,
}
/** Picked, dropped or pasted into the field itself, not handed over by a page. */
const attach = async (name = 'plan.txt') => {
  const input = document.querySelector<HTMLInputElement>('input[type=file]')
  if (!input) throw new Error('no attach button')
  const files = [new File(['x'], name, { type: 'text/plain' })]
  Object.defineProperty(input, 'files', { configurable: true, value: files })
  await act(async () => {
    input.dispatchEvent(new Event('change', { bubbles: true }))
  })
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 60))
  })
}

it('goes with the words, stored once', async () => {
  await show()
  await arrives(ask())
  await type('like this')
  await attach()
  await enter()
  await settled()
  expect(sent()).toEqual([
    [{ header: 'Tree', other: 'like this', attachments: [plan] }],
  ])
  expect(calls('put')).toHaveLength(1)
  expect(state.files).toEqual([])
  expect(panels()).toHaveLength(0)
})

it('alone is an answer, and survives a reload', async () => {
  await show()
  await arrives(ask())
  await attach()
  await reload()
  await show()
  expect(field().textContent).toContain('plan.txt')
  await enter()
  await settled()
  expect(sent()).toEqual([[{ header: 'Tree', attachments: [plan] }]])
  expect(calls('put')).toHaveLength(1)
})

it('goes with the ticks it was added to, but not beside a pick that replaces it', async () => {
  await show()
  await arrives(ask({ questions: [{ ...tree, multiSelect: true }] }))
  await click('Pear')
  await attach()
  await click('Submit answer')
  await settled()
  expect(sent()[0]).toEqual([
    { header: 'Tree', choices: ['Pear'], attachments: [plan] },
  ])

  await arrives(ask({ questionId: 'q2' }))
  await attach('other.txt')
  await click('Plum')
  await advanced()
  await settled()
  expect(sent()[1]).toEqual([{ header: 'Tree', choice: 'Plum' }])
  // It waits with the message instead.
  expect(state.files).toMatchObject([
    { name: 'other.txt', attachmentId: 'a_2' },
  ])
})

it('that cannot be stored stops the answer and says so', async () => {
  refuse = true
  await show()
  await arrives(ask())
  await type('like this')
  await attach()
  await enter()
  await settled()
  expect(answer).not.toHaveBeenCalled()
  expect(panels()[0].querySelector('[role=alert]')?.textContent).toContain(
    'Could not store plan.txt: the disk is full',
  )
  expect(field().textContent).toContain('like this')
  expect(field().textContent).toContain('plan.txt')
  refuse = false
  await enter()
  await settled()
  expect(sent()[0][0].attachments).toEqual([plan])
})

it('taken off again is deleted from the store and not sent', async () => {
  await show()
  await arrives(ask())
  await attach()
  await type('without it')
  await settled()
  expect(calls('delete')).toHaveLength(1)
  await enter()
  await settled()
  expect(sent()).toEqual([[{ header: 'Tree', other: 'without it' }]])
})

it('is offered only where the answer takes files; a dropped one joins the message', async () => {
  await show()
  await arrives(ask({ takesFiles: false }))
  expect(button('attach files')).toBeUndefined()
  await type('a fi')
  await act(async () => {
    const data = {
      files: [new File(['x'], 'plan.txt', { type: 'text/plain' })],
      types: ['Files'],
      items: [],
    }
    for (const name of ['dragenter', 'dragover', 'drop']) {
      const event = new Event(name, { bubbles: true, cancelable: true })
      Object.defineProperty(event, 'dataTransfer', { value: data })
      field().dispatchEvent(event)
    }
  })
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 60))
  })
  expect(state.files).toMatchObject([{ name: 'plan.txt' }])
  expect(field().textContent?.trim()).toBe('a fi')
  expect(appended.mock.calls.at(-1)?.[1].content).toContain('takes no files')
})

it('read from the disk only after the question closed, joins the message', async () => {
  await show()
  await arrives(ask())
  const input = document.querySelector<HTMLInputElement>(
    'footer input[type=file]',
  )
  let read = () => {}
  const file = new File(['x'], 'plan.txt', { type: 'text/plain' })
  const slow = vi
    .spyOn(FileReader.prototype, 'readAsDataURL')
    .mockImplementation(function (this: FileReader) {
      read = () => {
        Object.defineProperty(this, 'result', {
          value: 'data:text/plain;base64,eA==',
        })
        this.onload?.({} as ProgressEvent<FileReader>)
      }
    })
  Object.defineProperty(input, 'files', { configurable: true, value: [file] })
  await act(async () => {
    input?.dispatchEvent(new Event('change', { bubbles: true }))
  })
  settle('q1', { outcome: 'withdrawn' })
  await rings()
  expect(panels()).toHaveLength(0)
  slow.mockRestore()
  await act(async () => read())
  await settled()
  expect(state.files).toMatchObject([{ name: 'plan.txt' }])
})

describe('read from the disk only after its box has gone', () => {
  const pick = async (name: string) => {
    const input = document.querySelector<HTMLInputElement>('input[type=file]')
    if (!input) throw new Error('no attach button')
    const files = [new File(['x'], name, { type: 'text/plain' })]
    Object.defineProperty(input, 'files', { configurable: true, value: files })
    input.dispatchEvent(new Event('change', { bubbles: true }))
  }
  const read = () =>
    act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 80))
    })

  it('joins the files of its answer', async () => {
    await show()
    await arrives(ask({ questions: [tree, { ...tree, header: 'Place' }] }))
    await type('see these')
    await attach('one.txt')
    await act(async () => {
      await pick('two.txt')
      button('Next question').click()
    })
    await read()
    await click('Previous question')
    await settled()
    expect(field().textContent).toContain('one.txt')
    expect(field().textContent).toContain('two.txt')
    expect(calls('delete')).toHaveLength(0)
  })

  // Prevents: a file that goes out unseen, or that the next one drops.
  it('shows in the box, which holds the answer to the same question', async () => {
    await show()
    await arrives(ask({ questions: [{ ...tree, multiSelect: true }] }))
    await type('see these')
    await act(async () => {
      await pick('two.txt')
      button('Pear').click()
    })
    await read()
    expect(field().textContent).toContain('two.txt')
    await attach('three.txt')
    await click('Submit answer')
    await settled()
    expect(calls('delete')).toHaveLength(0)
    expect(sent()[0][0].attachments).toMatchObject([
      { name: 'two.txt' },
      { name: 'three.txt' },
    ])
  })

  it('joins the message alone, once the answer is out', async () => {
    await show()
    await arrives(ask())
    await type('see this')
    await attach('one.txt')
    await act(async () => {
      await pick('two.txt')
      button('Submit answer').click()
    })
    await read()
    expect(sent()[0][0].attachments).toMatchObject([{ name: 'one.txt' }])
    expect(state.files).toMatchObject([{ name: 'two.txt' }])
  })
})

it('stored by another upload meanwhile is not stored again', async () => {
  const waiting: (() => void)[] = []
  const put = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (fn, payload) => {
    if (fn === 'session::put-attachment') {
      await new Promise<void>((resolve) => waiting.push(resolve))
    }
    return put?.(fn, payload)
  })
  await show()
  await arrives(ask())
  await attach('one.txt')
  await attach('two.txt')
  await enter()
  // The second one is there before the first.
  for (const at of [1, 0]) {
    await act(async () => waiting[at]())
    await settled()
  }
  await settled()
  expect(calls('put')).toHaveLength(2)
  expect(sent()[0][0].attachments).toHaveLength(2)
})

it('past the harness’s limit, a picture goes as a file, and it says so', async () => {
  const picture = (name: string) => ({
    id: name,
    name,
    size: 1,
    type: 'image/png',
    attachmentId: `a_${name}`,
  })
  images.expand.mockImplementation(async (files: { id: string }[]) => ({
    blocks: [],
    read: [],
    failures: [],
    images: files.map((file) => ({
      type: 'image',
      mime: 'image/png',
      data: 'x'.repeat(4 * 1024 * 1024),
      attachment_id: `a_${file.id}`,
    })),
  }))
  await show()
  await arrives(ask())
  await act(async () =>
    writeAnswer(draftKey('s-1', 'q1'), 0, {
      files: [picture('one'), picture('two')],
    }),
  )
  await click('Submit answer')
  await settled()
  const types = sent()[0][0].attachments?.map((block) => block.type)
  expect(types).toEqual(['file', 'file', 'image'])
  expect(appended.mock.calls.at(-1)?.[1].content).toContain('Not all pictures')
  images.expand.mockReset()
})
