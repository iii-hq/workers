import { expect, it } from 'vitest'
import { parseNewChatProject, withNewChatProject } from './ask-project'

it('asks unless the setting says otherwise', () => {
  expect(parseNewChatProject(null)).toBe('ask')
  expect(parseNewChatProject({ newChat: { project: 'nonsense' } })).toBe('ask')
  expect(parseNewChatProject({ newChat: 'broken' })).toBe('ask')
  expect(parseNewChatProject({ newChat: { project: 'last' } })).toBe('last')
})

it('keeps every other setting', () => {
  expect(
    withNewChatProject({ http_port: 1, newChat: { other: 2 } }, 'last'),
  ).toEqual({ http_port: 1, newChat: { other: 2, project: 'last' } })
})
