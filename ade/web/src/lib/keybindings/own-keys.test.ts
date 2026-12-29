import { afterEach, expect, it } from 'vitest'
import {
  ownKeysFor,
  readOwnKeys,
  setOwnKeys,
  subscribeOwnKeys,
  withKeys,
} from './own-keys'

afterEach(() => setOwnKeys({}))

it('reads one key, several, none, and other ones for a Mac', () => {
  setOwnKeys(
    readOwnKeys({
      one: 'Alt+J',
      several: ['Alt+J', 'Mod+J'],
      none: [],
      mac: { mac: 'Ctrl+Cmd+J' },
    }),
  )
  expect(ownKeysFor('one', 'mac')).toEqual(['Alt+J'])
  expect(ownKeysFor('several', 'other')).toEqual(['Alt+J', 'Mod+J'])
  expect(ownKeysFor('none', 'other')).toEqual([])
  expect(ownKeysFor('mac', 'mac')).toEqual(['Ctrl+Cmd+J'])
  expect(ownKeysFor('mac', 'other')).toBeUndefined()
  expect(ownKeysFor('constructor', 'other')).toBeUndefined()
})

it('leaves the default where the file says nothing it can read', () => {
  for (const junk of [undefined, null, 'x', ['x'], 3])
    expect(readOwnKeys(junk)).toEqual({})
  setOwnKeys(readOwnKeys({ a: 'Alt+', b: 5, c: ['Hyper+J', 'Alt+J'] }))
  expect(ownKeysFor('a', 'other')).toBeUndefined()
  expect(ownKeysFor('b', 'other')).toBeUndefined()
  expect(ownKeysFor('c', 'other')).toEqual(['Alt+J'])
})

it('writes one platform and keeps the rest of the section', () => {
  const section = { a: 'Alt+J', b: { mac: 'Cmd+J' }, unknown: 'Alt+U' }
  expect(withKeys(section, 'a', 'mac', ['Ctrl+J'])).toEqual({
    a: { mac: 'Ctrl+J', other: 'Alt+J' },
    b: { mac: 'Cmd+J' },
    unknown: 'Alt+U',
  })
  expect(withKeys(section, 'b', 'mac', [])).toMatchObject({ b: { mac: [] } })
  expect(withKeys({ b: { mac: 'Cmd+J' } }, 'b', 'mac', null)).toBeUndefined()
})

it('tells only of a change', () => {
  let told = 0
  const stop = subscribeOwnKeys(() => {
    told += 1
  })
  setOwnKeys(readOwnKeys({ a: 'Alt+J' }))
  setOwnKeys(readOwnKeys({ a: 'Alt+J' }))
  stop()
  expect(told).toBe(1)
})
