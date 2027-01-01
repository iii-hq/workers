import { expect, it } from 'vitest'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { stepWords } from './step-words'

const call: FunctionCallMessage = {
  id: 'c',
  role: 'function-call',
  functionId: 'files::read',
  input: { path: 'a.ts' },
  createdAt: 1,
}
const renderer: FunctionCallRenderer = {
  id: 'files',
  isMatch: (id) => id === 'files::read',
  tryRender: () => null,
  redactRaw: () => ({ path: 'hidden' }),
  rowSummary: (m) => ({ title: `Read ${(m.input as { path: string }).path}` }),
}

it('takes the worker, then the description, then the function id', () => {
  const described = { ...call, description: ' Look ' }
  expect(stepWords(described, [renderer])).toBe('Read hidden')
  expect(stepWords(described, [])).toBe('Look')
  // The worker's words come from what its row may show.
  expect(stepWords(call, [renderer])).toBe('Read hidden')
  expect(stepWords(call, [])).toBe('files::read')
})
