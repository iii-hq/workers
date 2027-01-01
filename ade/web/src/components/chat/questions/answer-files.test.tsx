// @vitest-environment jsdom
import { act } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { attachToComposer } from '@/lib/composer-insert'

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
  chat,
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
  until,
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
  await until(() => expect(field().textContent).toContain(name))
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
  await until(() => expect(state.files).toMatchObject([{ name: 'plan.txt' }]))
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

/** Picks a file that is read from the disk once this is called. */
const pickSlow = async (name = 'slow.txt') => {
  const input = document.querySelector<HTMLInputElement>('input[type=file]')
  let read = () => {}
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
  const file = new File(['x'], name, { type: 'text/plain' })
  Object.defineProperty(input, 'files', { configurable: true, value: [file] })
  await act(async () => {
    input?.dispatchEvent(new Event('change', { bubbles: true }))
  })
  slow.mockRestore()
  return async () => {
    await act(async () => read())
    await settled()
  }
}

describe('read from the disk only after its box has gone', () => {
  const pick = async (name: string) => {
    const input = document.querySelector<HTMLInputElement>('input[type=file]')
    if (!input) throw new Error('no attach button')
    const files = [new File(['x'], name, { type: 'text/plain' })]
    Object.defineProperty(input, 'files', { configurable: true, value: files })
    input.dispatchEvent(new Event('change', { bubbles: true }))
  }

  it('joins the files of its answer', async () => {
    await show()
    await arrives(ask({ questions: [tree, { ...tree, header: 'Place' }] }))
    await type('see these')
    await attach('one.txt')
    await act(async () => {
      await pick('two.txt')
      button('Next question').click()
    })
    await until(() => expect(calls('put')).toHaveLength(2))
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
    await until(() => expect(field().textContent).toContain('two.txt'))
    await attach('three.txt')
    await click('Submit answer')
    await settled()
    expect(calls('delete')).toHaveLength(0)
    expect(sent()[0][0].attachments).toMatchObject([
      { name: 'two.txt' },
      { name: 'three.txt' },
    ])
  })

  // Prevents: a box that still takes itself for the one on screen, and writes
  // its own list over what came since.
  it('joins what another late one brought, and what was attached since', async () => {
    await show()
    await arrives(ask({ questions: [{ ...tree, multiSelect: true }] }))
    await type('see these')
    const readOne = await pickSlow('one.txt')
    await click('Pear')
    await settled()
    const readTwo = await pickSlow('two.txt')
    await readOne()
    await attach('three.txt')
    await readTwo()
    for (const name of ['one.txt', 'two.txt', 'three.txt']) {
      expect(field().textContent).toContain(name)
    }
    expect(calls('delete')).toHaveLength(0)
  })

  // Prevents: a question that was left and is back taken for one never left.
  it('joins what was attached once its question is back', async () => {
    await show()
    await arrives(ask({ questions: [tree, { ...tree, header: 'Place' }] }))
    await type('see these')
    const readOne = await pickSlow('one.txt')
    await click('Next question')
    await settled()
    await click('Previous question')
    await settled()
    await attach('two.txt')
    await readOne()
    expect(field().textContent).toContain('one.txt')
    expect(field().textContent).toContain('two.txt')
    expect(calls('delete')).toHaveLength(0)
  })

  it('leaves the box of another question as it is', async () => {
    await show()
    await arrives(ask({ questions: [tree, { ...tree, header: 'Place' }] }))
    await type('see these')
    const readOne = await pickSlow('one.txt')
    await click('Next question')
    await settled()
    const second = field()
    await readOne()
    expect(field()).toBe(second)
    await click('Previous question')
    await settled()
    expect(field().textContent).toContain('one.txt')
  })

  it('shows in another view of the chat as well', async () => {
    await show(chat, ['a', 'b'])
    await arrives(ask({ questions: [{ ...tree, multiSelect: true }] }))
    await type('see these')
    const readOne = await pickSlow('one.txt')
    await click('Pear')
    await settled()
    await readOne()
    expect(field(0).textContent).toContain('one.txt')
    expect(field(1).textContent).toContain('one.txt')
  })

  it('joins what was attached after another chat was looked at', async () => {
    await show()
    await arrives(ask())
    await type('see these')
    const readOne = await pickSlow('one.txt')
    await show(chat, ['b'])
    await attach('two.txt')
    await readOne()
    expect(field().textContent).toContain('one.txt')
    expect(field().textContent).toContain('two.txt')
    expect(calls('delete')).toHaveLength(0)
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
    await until(() => expect(state.files).toMatchObject([{ name: 'two.txt' }]))
    expect(sent()[0][0].attachments).toMatchObject([{ name: 'one.txt' }])
  })
})

describe('of the message, read from the disk only after its box has gone', () => {
  const names = () => state.files.map((file) => file.name)
  const handOver = async () => {
    await act(async () => {
      attachToComposer([new File(['x'], 'page.txt', { type: 'text/plain' })])
    })
    await until(() => expect(names()).toContain('page.txt'))
  }

  // Prevents: the old box's list written over what came since.
  it('leaves what a page added while a question was open', async () => {
    await show()
    await attach('first.txt')
    const read = await pickSlow()
    await arrives(ask())
    await handOver()
    await read()
    expect(names()).toEqual(['first.txt', 'page.txt', 'slow.txt'])
    expect(field().textContent?.trim()).toBe('')
  })

  it('shows beside it once the message is back', async () => {
    await show()
    const read = await pickSlow()
    await arrives(ask())
    await handOver()
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    await read()
    expect(names()).toEqual(['page.txt', 'slow.txt'])
    expect(field().textContent).toContain('page.txt')
    expect(field().textContent).toContain('slow.txt')
  })

  it('shows once the question has closed, and nothing else happened', async () => {
    await show()
    const read = await pickSlow()
    await arrives(ask())
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    await read()
    expect(names()).toEqual(['slow.txt'])
    expect(field().textContent).toContain('slow.txt')
  })

  it('leaves what was attached in the box that came after', async () => {
    await show()
    await attach('first.txt')
    const read = await pickSlow()
    await arrives(ask())
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    await attach('second.txt')
    await read()
    expect(names()).toEqual(['first.txt', 'second.txt', 'slow.txt'])
  })

  it('leaves another late one, for which the box was replaced again', async () => {
    await show()
    const read = await pickSlow()
    await arrives(ask())
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    const readNext = await pickSlow('slower.txt')
    await read()
    await readNext()
    expect(names()).toEqual(['slow.txt', 'slower.txt'])
    expect(field().textContent).toContain('slower.txt')
  })

  it('leaves what was attached after another chat was looked at', async () => {
    await show()
    const read = await pickSlow()
    await show(chat, ['b'])
    await attach('second.txt')
    await read()
    expect(names()).toEqual(['second.txt', 'slow.txt'])
    expect(field().textContent).toContain('slow.txt')
  })

  // Prevents: a caret and an undo history lost with every file.
  it('is not what a file read in time is taken for: the box stays', async () => {
    await show()
    const first = field()
    await attach('first.txt')
    expect(field()).toBe(first)
    await arrives(ask())
    settle('q1', { outcome: 'withdrawn' })
    await rings()
    const second = field()
    expect(second).not.toBe(first)
    await attach('second.txt')
    expect(field()).toBe(second)
    expect(names()).toEqual(['first.txt', 'second.txt'])
  })

  it('does not double the files the message began with', async () => {
    state.files = [
      { id: 'saved', name: 'saved.txt', type: 'text/plain', size: 1 },
    ]
    await show()
    const read = await pickSlow()
    await arrives(ask())
    await read()
    expect(names()).toEqual(['saved.txt', 'slow.txt'])
  })

  it('brings no file back that was taken off since', async () => {
    await show()
    await attach('first.txt')
    const read = await pickSlow()
    await arrives(ask())
    state.files = []
    await read()
    expect(names()).toEqual(['slow.txt'])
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
