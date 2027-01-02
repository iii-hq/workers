import { expect, it } from 'vitest'
import { browserSettings } from './browser-settings'
import { allowed } from './browser-values'
import { problem, visible } from './setup'

const examples: Record<(typeof browserSettings)[number]['key'], [string, string]> = {
  'iii-theme': ['system', 'blue'],
  'iii-completion-bell-enabled': ['true', 'TRUE'],
  'iii-ui-sounds-enabled': ['false', '0'],
  'iii-send-key': ['mod-enter', 'shift'],
  'iii-new-chat-mode': ['dialog', 'popup'],
  'iii.composer.starters.hidden': ['1', 'true'],
  'iii-chat-list-view': [
    '{"kinds":["user","automation"],"grouping":"harness","sort":"created"}',
    '{"kinds":[],"grouping":"project","sort":"other"}',
  ],
  'iii-chat-pinned-models': [
    '[{"id":"provider::model","effort":"default"}]',
    '[{"id":"provider::model","effort":"default","other":true}]',
  ],
  'iii-context-order': ['["project","worker:section"]', '["project",1]'],
  'iii-context-hidden': ['[]', JSON.stringify(['x'.repeat(101)])],
  'iii.quick-edit.model': ['provider::model-1', 'https://other'],
  'iii.quick-edit.effort': ['ultra', 'anything'],
  'iii.computer.pointer-mode': ['trackpad', 'mouse'],
  'iii-console:database:sql-row-limit': ['0', '999'],
  'iii::ide::scm-view-mode': ['list', 'flat'],
  'iii::ide::scm-show-unversioned': ['true', '1'],
  'iii::ide::timeline-view-mode': ['tree', 'calendar'],
  'iii-voice-dictation-key': ['right_ctrl', 'left_alt'],
}

it.each(browserSettings)('checks $key before offering or writing it', ({ key }) => {
  const [valid, invalid] = examples[key]
  expect(allowed(key, valid)).toBe(true)
  expect(allowed(key, invalid)).toBe(false)
  expect(allowed(key, null)).toBe(false)
})

it('rejects long lists, extra fields and unknown keys', () => {
  expect(allowed('iii-context-hidden', JSON.stringify(Array.from({ length: 129 }, (_, i) => String(i))))).toBe(false)
  expect(
    allowed(
      'iii-chat-pinned-models',
      JSON.stringify(Array.from({ length: 6 }, (_, i) => ({ id: 'a::' + i, effort: 'low' }))),
    ),
  ).toBe(false)
  expect(allowed('iii-chat-list-view', '{"kinds":[],"grouping":"none","sort":"title","extra":1}')).toBe(false)
  expect(allowed('constructor', 'dark')).toBe(false)
})

it('preserves newlines and tabs and shows controls and directional characters', () => {
  expect(visible('\t\n\r\u0000\u007f\u009f\u00ad\u206f\ufeff\u{e0fff}')).toBe(
    '\t\n\r⟨U+0000⟩⟨U+007F⟩⟨U+009F⟩⟨U+00AD⟩⟨U+206F⟩⟨U+FEFF⟩⟨U+E0FFF⟩',
  )
})

it('does not repeat request data in errors and handles an older worker', () => {
  expect(problem(Error('handler error: Bad input private password.'), 'private password')).not.toContain(
    'private password',
  )
  expect(problem(Error('Bad input YWJj.'), 'password', 'YWJj')).not.toContain('YWJj')
  expect(problem(Error('Function directory::mine::look not found'))).toBe('This needs a newer iii-directory.')
})
