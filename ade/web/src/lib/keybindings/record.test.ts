import { afterEach, expect, it } from 'vitest'
import { readOwnKeys, setOwnKeys } from './own-keys'
import { bindingFromEvent, whyNotKeys } from './record'

const event = (key: string, held = '', code?: string) => ({
  key,
  code,
  ctrlKey: held.includes('c'),
  metaKey: held.includes('m'),
  altKey: held.includes('a'),
  shiftKey: held.includes('s'),
})
afterEach(() => setOwnKeys({}))

it('names what was pressed, so that the same press matches it', () => {
  expect(bindingFromEvent(event('j', 'c'), 'other')).toBe('Ctrl+J')
  expect(bindingFromEvent(event('J', 'ms'), 'mac')).toBe('Cmd+Shift+J')
  // Option types another character there.
  expect(bindingFromEvent(event('∆', 'a', 'KeyJ'), 'mac')).toBe('Alt+J')
  expect(bindingFromEvent(event('?', 'cs', 'Slash'), 'other')).toBe('Ctrl+?')
  expect(bindingFromEvent(event('ArrowUp', 'as'), 'other')).toBe(
    'Alt+Shift+ArrowUp',
  )
  expect(bindingFromEvent(event(' ', 'c'), 'other')).toBe('Ctrl+Space')
  expect(bindingFromEvent(event('F6'), 'other')).toBe('F6')
})

it('waits while only modifiers are down, and refuses what it can’t name', () => {
  for (const key of ['Control', 'Shift', 'Alt', 'Meta', 'Dead', '+'])
    expect(bindingFromEvent(event(key, 'c'), 'other')).toBeNull()
})

it('says why an action can’t have the keys', () => {
  const why = (id: string, binding: string) => whyNotKeys(id, binding, 'other')
  expect(why('workspace.create', 'J')).toBe('add Ctrl or Alt')
  expect(why('workspace.create', 'Enter')).toBe('add Ctrl or Alt')
  expect(why('chat.latest', 'End')).toBeNull()
  expect(why('workspace.create', 'F6')).toBeNull()
  expect(why('workspace.create', 'Ctrl+W')).toBe('the browser owns it')
  expect(why('workspace.create', 'Alt+5')).toContain('Go to workspace 1–9')
  expect(why('workspace.create', 'Alt+T')).toBeNull()
  expect(why('workspace.selectByIndex', 'Alt+J')).toContain('a digit')
  expect(why('workspace.selectByIndex', 'Alt+Shift+4')).toContain(
    'Go to chat 1–9',
  )
  expect(why('workspace.selectByIndex', 'Ctrl+Shift+4')).toBeNull()
})

it('knows a key by what Shift prints on it, too', () => {
  const pressed = bindingFromEvent(event('}', 'cs', 'BracketRight'), 'other')
  expect(pressed).toBe('Ctrl+}')
  expect(whyNotKeys('workspace.create', pressed ?? '', 'other')).toContain(
    'Go to next chat',
  )
  expect(whyNotKeys('chat.next', pressed ?? '', 'other')).toBeNull()
})

it('looks at all nine digits where one stands for them', () => {
  setOwnKeys(readOwnKeys({ 'workspace.create': 'Ctrl+Shift+7' }))
  expect(whyNotKeys('chat.selectByIndex', 'Ctrl+Shift+1', 'other')).toContain(
    'New workspace',
  )
})

it('knows the person’s own keys, and those of the open pages', () => {
  setOwnKeys(readOwnKeys({ 'workspace.close': 'Alt+J' }))
  expect(whyNotKeys('workspace.create', 'Alt+J', 'other')).toContain(
    'Close workspace',
  )
  expect(whyNotKeys('workspace.create', 'Alt+W', 'other')).toBeNull()
  const pages = [
    { id: 'chat.latest', title: 'Scroll to end', bindings: ['Ctrl+End'] },
  ]
  expect(whyNotKeys('app.settings', 'Ctrl+End', 'other', pages)).toBe(
    'it is taken by "Scroll to end"',
  )
  expect(whyNotKeys('chat.latest', 'Ctrl+End', 'other', pages)).toBeNull()
})
