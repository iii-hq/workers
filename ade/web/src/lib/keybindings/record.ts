import {
  bindingMatchesEvent,
  conflictIdentity,
  isBareKey,
  isBrowserReserved,
  type KeyEventLike,
  type Platform,
  parseBinding,
} from './bindings'
import { KEYBINDINGS, shortcutClaimReason } from './registry'

const NAMES: Record<string, string> = { ' ': 'Space' }

/** The key of a press, as a binding writes it. */
function keyOf(event: KeyEventLike): string | null {
  const printed = /^(?:Key([A-Z])|Digit(\d))$/.exec(event.code ?? '')
  // Option turns a letter into another character, and Shift a digit.
  if (printed && !/^[a-z0-9]$/i.test(event.key)) {
    if (printed[2] || event.altKey) return printed[1] ?? printed[2]
  }
  if (
    ['Control', 'Shift', 'Alt', 'Meta', 'Dead', 'Process'].includes(event.key)
  )
    return null
  if (/^[a-z]$/.test(event.key)) return event.key.toUpperCase()
  return NAMES[event.key] ?? event.key
}

/**
 * The binding a press stands for; null while only modifiers are down, and for
 * a key a binding can't name.
 */
export function bindingFromEvent(
  event: KeyEventLike,
  platform: Platform,
): string | null {
  const key = keyOf(event)
  // `+` joins the keys of a binding, a space its chords.
  if (key === null || key === '+' || key === '') return null
  const letterOrName = key.length > 1 || /^[A-Z0-9]$/.test(key)
  const binding = [
    event.ctrlKey ? 'Ctrl' : '',
    event.metaKey ? 'Cmd' : '',
    event.altKey ? 'Alt' : '',
    // `?` says by itself that Shift is down.
    event.shiftKey && letterOrName ? 'Shift' : '',
    key,
  ]
    .filter((part) => part !== '')
    .join('+')
  return parseBinding(binding) && bindingMatchesEvent(binding, event, platform)
    ? binding
    : null
}

/** The keys of what the open pages offer. */
export interface TakenKeys {
  id: string
  title: string
  bindings: readonly string[]
}

/**
 * Why an action can't have these keys, as the end of "Not possible: …"; null
 * when it can.
 */
export function whyNotKeys(
  id: string,
  binding: string,
  platform: Platform,
  pages: readonly TakenKeys[] = [],
): string | null {
  const global = KEYBINDINGS.find((definition) => definition.id === id)
  const parsed = parseBinding(binding)
  if (
    isBareKey(binding) ||
    // Enter, Tab or an arrow has its own work everywhere but in one pane.
    (global &&
      parsed &&
      !(parsed.mod || parsed.meta || parsed.ctrl || parsed.alt) &&
      !/^F\d+$/.test(parsed.key))
  )
    return platform === 'mac' ? 'add ⌃, ⌥ or ⌘' : 'add Ctrl or Alt'
  if (global?.digitIndex && !/^[1-9]$/.test(parsed?.key ?? ''))
    return 'it needs a digit, which then stands for 1 to 9'
  const each = global?.digitIndex
    ? [...'123456789'].map((digit) => binding.replace(/[1-9]$/, digit))
    : [binding]
  for (const one of each) {
    if (isBrowserReserved(one, platform)) return 'the browser owns it'
    const reason = shortcutClaimReason(one, platform, id)
    if (reason) return reason
    const identity = conflictIdentity(one, platform)
    const taken = pages.find(
      (command) =>
        command.id !== id &&
        command.bindings.some(
          (own) => conflictIdentity(own, platform) === identity,
        ),
    )
    if (taken) return `it is taken by "${taken.title}"`
  }
  return null
}
