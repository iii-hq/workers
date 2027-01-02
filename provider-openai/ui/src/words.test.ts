import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { expect, it, vi } from 'vitest'
import { createImageRenderer, GENERATE_ID, READ_ID } from './image-renderer'

// The console's runtime; the words use none of it.
vi.mock('@iii-dev/console-ui', () => ({ IconButton: () => null, Skeleton: () => null }))

const path = '/data/images/cat-1.png'
const saved = { content: [], details: { content: [], details: { path } } }
const denied = { error: { details: { status: 'denied', denied_by: 'user' } } }

const words = (functionId: string, input: unknown, extra: Partial<FunctionCallMessage>) =>
  createImageRenderer({} as Host).rowSummary?.({
    id: 'm',
    role: 'function-call',
    functionId,
    input,
    createdAt: 0,
    ...extra,
  })

it.each([
  ['done', { output: saved }, { title: 'Made a picture', link: { text: 'a picture', to: { file: path } } }],
  ['running', { running: true }, { title: 'Making a picture' }],
  ['waiting', { pendingApproval: true }, { title: 'Make a picture' }],
  ['failed', { output: { error: 'no key' } }, { title: 'Failed to make a picture' }],
  ['declined', { output: denied }, { title: 'Declined to make a picture' }],
])('a picture, %s', (_, extra, summary) => {
  expect(words(GENERATE_ID, { prompt: 'a cat' }, extra)).toEqual(summary)
})

it('names the picture it read, and opens it where it is', () => {
  expect(words(READ_ID, { path: 'cat-1.png' }, { output: saved })).toEqual({
    title: 'Looked at cat-1.png',
    link: { text: 'cat-1.png', to: { file: path } },
  })
  expect(words(READ_ID, { path: 'cat-1.png' }, { output: { error: 'gone' } })).toEqual({
    title: 'Failed to look at cat-1.png',
  })
  expect(words(READ_ID, undefined, { running: true })).toBeNull()
})
