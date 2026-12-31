import { expect, it } from 'vitest'
import { keepAsText, variablesIn } from './variables'

it('finds each variable without a default once', () => {
  expect(variablesIn('Fix ${ticket} and ${ticket}, for ${TEAM}')).toEqual(['ticket', 'TEAM'])
  expect(variablesIn('${TEAM:web}, $ticket, {ticket}, ${}, ${1st}, $5')).toEqual([])
})

it('keeps a name as text, once', () => {
  const kept = keepAsText('Fix ${ticket}: ${TEAM:web}')
  expect(kept).toBe('Fix ${ticket:${ticket}}: ${TEAM:web}')
  expect(variablesIn(kept)).toEqual([])
  expect(keepAsText(kept)).toBe(kept)
})
