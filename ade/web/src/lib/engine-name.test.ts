// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { editedEngine, engineEdit } from './edit-engine'
import { nameForEveryone, parseEngineName, readEngineName } from './engine-name'
import {
  changeEngine,
  engineChoices,
  HOME_ENGINE_ID,
  loadSavedEngines,
  noteGivenName,
  pinRawStores,
  type SavedEngine,
  upsertSavedEngine,
} from './engines'
import { getIiiClient } from './iii-client'

vi.mock('./iii-client', () => ({ getIiiClient: vi.fn() }))

const engine: SavedEngine = {
  id: 'one',
  name: '10.0.0.3',
  url: 'ws://10.0.0.3:49134',
  addedAt: 1,
}
const nameOf = (id: string) =>
  engineChoices().find((choice) => choice.id === id)?.name

beforeEach(() => {
  localStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  upsertSavedEngine(engine)
})

describe('the name an engine gives itself', () => {
  it('shows where nobody typed one, and follows a change', () => {
    noteGivenName('one', 'Server')
    noteGivenName(HOME_ENGINE_ID, 'Desk')
    expect([nameOf('one'), nameOf(HOME_ENGINE_ID)]).toEqual(['Server', 'Desk'])
    noteGivenName('one', 'Big server')
    expect(nameOf('one')).toBe('Big server')
    noteGivenName('one', null)
    expect(nameOf('one')).toBe('10.0.0.3')
  })

  it('gives way to a name typed in this browser, and is back without that', () => {
    changeEngine('one', { name: 'Mine' })
    noteGivenName('one', 'Server')
    expect(nameOf('one')).toBe('Mine')
    changeEngine('one', { name: '' })
    expect(nameOf('one')).toBe('Server')
    changeEngine(HOME_ENGINE_ID, { name: 'Here' })
    noteGivenName(HOME_ENGINE_ID, 'Desk')
    expect(nameOf(HOME_ENGINE_ID)).toBe('Here')
  })

  it('leaves an iii Cloud computer the name it has there', () => {
    const cloud = { team: 't', computer: 'c' }
    upsertSavedEngine({ ...engine, cloud })
    noteGivenName('one', 'Server')
    expect(nameOf('one')).toBe('10.0.0.3')
  })

  it('stays only while the address stays the same, and so does trust', () => {
    const known: SavedEngine = { ...engine, given: 'Server', trusted: true }
    const to = (address: string) =>
      editedEngine(known, { ...engineEdit(known), address }, []) as SavedEngine
    expect(to(known.url)).toMatchObject({ given: 'Server', trusted: true })
    for (const address of [
      'ws://10.0.0.3:49134/other',
      'ws://10.0.0.4:49134',
    ]) {
      const moved = to(address)
      expect(moved.url).toBe(address)
      expect(moved).not.toHaveProperty('trusted')
      expect(moved).not.toHaveProperty('given')
    }
  })
})

describe('reading it', () => {
  it('takes one short line of text and nothing else', () => {
    expect(parseEngineName('  Server\n\u202egnp.exe ')).toBe('Server gnp.exe')
    expect(parseEngineName('👩‍💻 Desk')).toBe('👩‍💻 Desk')
    expect(parseEngineName('x'.repeat(90))).toHaveLength(64)
    for (const none of ['', ' \n ', 5, null, { name: 'x' }])
      expect(parseEngineName(none)).toBeNull()
  })

  it('leaves an entry of somebody else alone', async () => {
    const call = vi.fn(async () => ({ metadata: null, value: 'Theirs' }))
    await expect(readEngineName(call)).rejects.toThrow()
    expect(call).toHaveBeenCalledTimes(1)
  })
})

it('names the engine for every device', async () => {
  const call = vi.fn(async () => ({}))
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  await nameForEveryone('one', ' Server ')
  expect(call).toHaveBeenCalledWith('configuration::set', {
    id: 'console-engine-name',
    value: 'Server',
  })
  expect(loadSavedEngines()[0]).toMatchObject({
    name: '10.0.0.3',
    given: 'Server',
  })
  // A refused one changes nothing here either.
  call.mockRejectedValueOnce(new Error('refused'))
  await expect(nameForEveryone('one', 'Other')).rejects.toThrow()
  expect(nameOf('one')).toBe('Server')
})
