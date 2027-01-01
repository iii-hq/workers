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
  expect(kept).toBe('Fix ${-:$}{ticket id}: ${TEAM:web}')
  expect(variablesIn(kept)).toEqual([])
  expect(keepAsText(kept)).toBe(kept)
})

it('gives the model the text as it was written, whether the variable is set or not', () => {
  // As the engine replaces them, in one pass.
  const engine = (text: string, set: Record<string, string>) =>
    text.replace(/\$\{([^}:]+)(?::([^}]*))?\}/g, (_, name, fallback) => set[name] ?? fallback)
  const sets: Record<string, string>[] = [{}, { USER: 'ada', one: '1' }]
  for (const text of ['Sign as ${USER}', '$${USER}, ${a${USER}', '${one}${two}']) {
    expect(variablesIn(keepAsText(text))).toEqual([])
    for (const set of sets) expect(engine(keepAsText(text), set)).toBe(text)
  }
})
