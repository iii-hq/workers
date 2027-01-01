import type { SessionTurnSummaryProps } from '@iii-dev/console-ui'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { type DictationController, initialDictationReduceState } from '../lib/dictation'
import { createVoiceLiveSummary } from '.'

vi.mock('@iii-dev/console-ui', () => ({ StatusDot: () => null }))

function row(state: Partial<typeof initialDictationReduceState>, besideTheBar: boolean, forField = false): string {
  const now = { ...initialDictationReduceState, status: 'listening' as const, ...state }
  const controller = { subscribe: () => () => undefined, getState: () => now } as unknown as DictationController
  const { render: Row } = createVoiceLiveSummary(controller, besideTheBar, () => forField)
  return renderToStaticMarkup(<Row {...({} as SessionTurnSummaryProps)} />).replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim()
}

it('shows the words beside the recording bar as they come, and what to know meanwhile', () => {
  const notice = 'Live words stopped. Your words now come when each sentence ends.'
  expect(row({ partial: 'Ask the couriers' }, true)).toBe('Ask the couriers')
  expect(row({ committed: ['Ask the couriers first.'], committedIds: [0], partial: 'Then' }, true)).toBe('Ask the couriers first. Then')
  expect(row({ notice }, true)).toBe(`listening ${notice}`)
  expect(row({ status: 'idle', partial: 'Ask', notice }, true)).toBe('')
})

it('leaves the bar alone until there is something to show', () => {
  expect(row({}, true)).toBe('')
  expect(row({ status: 'starting' }, true)).toBe('')
  // Without the bar the row is all that says it listens.
  expect(row({}, false)).toBe('listening')
  expect(row({ status: 'starting' }, false)).toBe('starting…')
})

it('shows no words that are for another box, but still what to know', () => {
  expect(row({ committed: ['For the comment.'], committedIds: [0], partial: 'And' }, true, true)).toBe('')
  expect(row({ status: 'stopping' }, false, true)).toBe('')
  expect(row({ partial: 'And', notice: 'The microphone is gone.' }, true, true)).toBe('The microphone is gone.')
})
