import { describe, expect, it } from 'vitest'
import { defaultOf, errorAt, errorsIn, exampleOf, put, putNumber, putText, textAt } from './value'

describe('what is saved', () => {
  it('removes an emptied field with the parents that held nothing else', () => {
    const saved = { kinds: { commit: { template: 'T' } }, scopes: { 'project:p1': { style: 'Formal' } } }
    expect(putText(saved, ['kinds', 'commit', 'template'], ' \n')).toEqual({ scopes: saved.scopes })
    expect(putText(saved, ['scopes', 'project:p1', 'style'], '')).toEqual({ kinds: saved.kinds })
  })

  it('keeps settings it does not know, at every level', () => {
    const saved = {
      tone: 'warm',
      kinds: { commit: { emoji: false, template: 'T' } },
      scopes: { 'project:p1': { voice: 2, style: 'Formal' }, 'repo:o/n': { style: 'Short' } },
    }
    const next = putText(put(saved, ['kinds', 'commit', 'template'], undefined), ['scopes', 'project:p1', 'style'], '')
    expect(next).toEqual({
      tone: 'warm',
      kinds: { commit: { emoji: false } },
      scopes: { 'project:p1': { voice: 2 }, 'repo:o/n': { style: 'Short' } },
    })
    expect(saved.scopes['project:p1'].style).toBe('Formal')
  })

  it('saves a length as a number and leaves what is none to the host', () => {
    const path = ['kinds', 'commit', 'max_chars']
    expect(putNumber({}, path, ' 72 ')).toEqual({ kinds: { commit: { max_chars: 72 } } })
    expect(textAt(putNumber({}, path, '72'), path)).toBe('72')
    expect(textAt(putNumber({}, path, 'short'), path)).toBe('short')
    expect(textAt(putNumber({}, path, '7.'), path)).toBe('7.')
    expect(putNumber({ kinds: { commit: { max_chars: 72 } } }, path, '')).toEqual({})
  })
})

it('finds the message of a field and of what is in it', () => {
  const errors = new Map([['/scopes/repo:o~1n/kinds/commit/max_chars', 'must be a number']])
  expect(errorAt(errors, ['scopes', 'repo:o/n', 'kinds', 'commit', 'max_chars'])).toBe('must be a number')
  expect(errorAt(errors, ['scopes', 'repo:o/n'])).toBe('must be a number')
  expect(errorAt(errors, ['scopes', 'repo:o'])).toBeUndefined()
})

it('reads a default from the schema', () => {
  expect(defaultOf({ properties: { thinking: { default: 'low' } } }, 'thinking')).toBe('low')
  expect(defaultOf(null, 'thinking')).toBeUndefined()
  expect(exampleOf({ properties: { small_models: { examples: [['a', 'b']] } } }, 'small_models')).toEqual(['a', 'b'])
  expect(exampleOf({}, 'small_models')).toBeUndefined()
})

it('hands a part of the entry its own messages', () => {
  const errors = new Map([
    ['/writing/style', 'must be text'],
    ['/writing_more/style', 'no'],
    ['/providers/openai', 'no'],
  ])
  expect([...errorsIn(errors, 'writing')]).toEqual([['/style', 'must be text']])
})
