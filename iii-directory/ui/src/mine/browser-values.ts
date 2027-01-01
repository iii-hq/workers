import { browserSettings } from './browser-settings'

type Key = (typeof browserSettings)[number]['key']
const oneOf =
  (...choices: string[]) =>
  (value: string) =>
    choices.includes(value)
const boolean = oneOf('true', 'false')
const layout = oneOf('tree', 'list')

function json(check: (data: unknown) => boolean) {
  return (value: string) => {
    if (value.length > 16384) return false
    try {
      return check(JSON.parse(value))
    } catch {
      return false
    }
  }
}

const context = json(
  (data) =>
    Array.isArray(data) &&
    data.length <= 128 &&
    new Set(data).size === data.length &&
    data.every(
      (id) => typeof id === 'string' && /^[a-zA-Z0-9._:/-]{1,100}$/.test(id) && !Object.hasOwn(Object.prototype, id),
    ),
)

const chatList = json((data) => {
  if (!data || typeof data !== 'object' || Object.keys(data).length !== 3) return false
  const { kinds, grouping, sort } = data as Record<string, unknown>
  return (
    Array.isArray(kinds) &&
    new Set(kinds).size === kinds.length &&
    kinds.every(oneOf('user', 'automation', 'e2e')) &&
    typeof grouping === 'string' &&
    oneOf('none', 'recent', 'project', 'harness')(grouping) &&
    typeof sort === 'string' &&
    oneOf('activity', 'created', 'title')(sort)
  )
})

// Model ids follow mine.rs. Only the console’s known effort levels travel between providers.
function model(value: unknown) {
  return (
    typeof value === 'string' && value.length <= 200 && !value.includes('//') && /^[\w.:@/-]+::[\w.:@/-]+$/.test(value)
  )
}
const effort = oneOf('default', 'off', 'none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'ultra')
const pins = json(
  (data) =>
    Array.isArray(data) &&
    data.length <= 5 &&
    data.every(
      (pin) => pin && typeof pin === 'object' && Object.keys(pin).length === 2 && model(pin.id) && effort(pin.effort),
    ) &&
    new Set(data.map((pin) => pin.id)).size === data.length,
)

const checks: Record<Key, (value: string) => boolean> = {
  'iii-theme': oneOf('system', 'dark', 'light'),
  'iii-completion-bell-enabled': boolean,
  'iii-ui-sounds-enabled': boolean,
  'iii-send-key': oneOf('enter', 'mod-enter', 'alt-enter', 'shift-enter'),
  'iii-new-chat-mode': oneOf('page', 'dialog'),
  'iii.composer.starters.hidden': oneOf('1'),
  'iii-chat-list-view': chatList,
  'iii-chat-pinned-models': pins,
  'iii-context-order': context,
  'iii-context-hidden': context,
  'iii.quick-edit.model': model,
  'iii.quick-edit.effort': effort,
  'iii.computer.pointer-mode': oneOf('touch', 'trackpad'),
  'iii-console:database:sql-row-limit': oneOf('0', '100', '500', '1000', '5000'),
  'iii::ide::scm-view-mode': layout,
  'iii::ide::scm-show-unversioned': boolean,
  'iii::ide::timeline-view-mode': layout,
  'iii-voice-dictation-key': oneOf('right_alt', 'right_ctrl', 'right_shift', 'right_meta', 'off'),
}

export function allowed(key: string, value: unknown): value is string {
  const setting = browserSettings.find((item) => item.key === key)
  return !!setting && typeof value === 'string' && checks[setting.key](value)
}
