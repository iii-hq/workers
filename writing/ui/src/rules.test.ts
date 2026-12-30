import { describe, expect, it } from 'vitest'
import { isChanged, kindText, putInstructions, sameAs, textWhenEmpty } from './rules'

const PROJECT = ['scopes', 'project:p1']

describe('title instructions of an older version', () => {
  const old = { title_instructions: 'Always in English', model: 'a::b' }

  it('show in the one field, and are cleared with it', () => {
    expect(kindText(old, [], 'title', 'instructions')).toBe('Always in English')
    expect(isChanged(old, [], 'title')).toBe(true)
    expect(putInstructions(old, [], 'title', '')).toEqual({ model: 'a::b' })
  })

  it('move to the title kind with the first change', () => {
    expect(putInstructions(old, [], 'title', 'In Latin')).toEqual({
      model: 'a::b',
      kinds: { title: { instructions: 'In Latin' } },
    })
  })

  it('are left alone by other kinds and by a project', () => {
    expect(putInstructions(old, [], 'commit', 'Say why')).toMatchObject(old)
    expect(putInstructions(old, PROJECT, 'title', 'In Latin')).toMatchObject(old)
    expect(kindText(old, PROJECT, 'title', 'instructions')).toBe('')
  })
})

describe('what counts while a field is empty', () => {
  it('is the general setting in a project, and that of titles for a chat', () => {
    const value = {
      title_instructions: 'Always in English',
      kinds: { commit: { template: 'T' } },
      scopes: { 'project:p1': { kinds: { title: { instructions: 'In Latin' } } } },
    }
    expect(textWhenEmpty(value, PROJECT, 'commit', 'template')).toBe('T')
    expect(textWhenEmpty(value, [], 'commit', 'template')).toBe('')
    expect(textWhenEmpty(value, [], 'chat', 'instructions')).toBe('Always in English')
    expect(textWhenEmpty(value, PROJECT, 'chat', 'instructions')).toBe('In Latin')
  })

  it('is named for the model as the worker decides it', () => {
    expect(sameAs({}, [], 'commit', 'model')).toBe('Same as above')
    expect(sameAs({}, [], 'chat', 'model')).toBe('Same as titles')
    expect(sameAs({}, PROJECT, 'commit', 'model')).toBe('As usual')
    const value = { scopes: { 'project:p1': { model: 'a::b', kinds: { title: { model: 'a::c' } } } } }
    expect(sameAs(value, PROJECT, 'commit', 'model')).toBe('Same as above')
    expect(sameAs(value, PROJECT, 'chat', 'model')).toBe('Same as titles')
    expect(sameAs(value, PROJECT, 'chat', 'thinking')).toBe('As usual')
  })
})
