import { expect, it } from 'vitest'
import { keepAsText, variablesIn } from './variables'

it('finds each variable without a default once, whatever its name', () => {
  expect(variablesIn('Fix ${ticket} and ${ticket}, for ${TEAM}')).toEqual(['ticket', 'TEAM'])
  // The engine takes these for names as well.
  expect(variablesIn('${customer.name} ${ticket-id} ${ticket id} ${1st}')).toEqual([
    'customer.name',
    'ticket-id',
    'ticket id',
    '1st',
  ])
  expect(variablesIn('${TEAM:web}, ${TEAM:}, $ticket, {ticket}, ${}, $5')).toEqual([])
})

it('keeps a name as text, once', () => {
  const kept = keepAsText('Fix ${ticket id}: ${TEAM:web}')
  expect(kept).toBe('Fix ${ticket id:${ticket id}}: ${TEAM:web}')
  expect(variablesIn(kept)).toEqual([])
  expect(keepAsText(kept)).toBe(kept)
})
