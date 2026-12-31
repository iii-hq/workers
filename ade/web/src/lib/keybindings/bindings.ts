/**
 * Binding strings, and the three things the console does with them: format one
 * for the reader's keyboard, test a key event against one, and decide whether
 * two of them collide.
 *
 * A binding is modifiers and a key joined by `+`: `Mod+K`, `Mod+Shift+P`,
 * `Escape`, `?`. `Mod` is the platform's primary modifier, so a binding is
 * written once and reads as ⌘ on a Mac and Ctrl everywhere else. Nothing here
 * knows what any binding DOES; that is the registry's job.
 */

export type Platform = 'mac' | 'other'

export type ParsedBinding = {
  mod: boolean
  meta: boolean
  ctrl: boolean
  alt: boolean
  shift: boolean
  key: string
}

const MODIFIERS = ['Mod', 'Cmd', 'Ctrl', 'Alt', 'Shift'] as const

/** Named keys, canonical token to the `KeyboardEvent.key` value it matches. */
const NAMED_KEYS: Record<string, string> = {
  Escape: 'Escape',
  Enter: 'Enter',
  Tab: 'Tab',
  Space: ' ',
  Backspace: 'Backspace',
  Delete: 'Delete',
  ArrowUp: 'ArrowUp',
  ArrowDown: 'ArrowDown',
  ArrowLeft: 'ArrowLeft',
  ArrowRight: 'ArrowRight',
  ...Object.fromEntries(
    [
      'Home',
      'End',
      'PageUp',
      'PageDown',
      'Insert',
      'Clear',
      'Pause',
      'PrintScreen',
      'ScrollLock',
      'ContextMenu',
      'Help',
      ...Array.from({ length: 24 }, (_, index) => `F${index + 1}`),
    ].map((key) => [key, key]),
  ),
}

/** What people write by hand for a named key, in lower case. The short names
 *  are T3 Code's `KEY_TOKEN_ALIASES`. */
const KEY_NAMES: ReadonlyMap<string, string> = new Map([
  ...Object.keys(NAMED_KEYS).map((key) => [key.toLowerCase(), key] as const),
  ['esc', 'Escape'],
  ['up', 'ArrowUp'],
  ['down', 'ArrowDown'],
  ['left', 'ArrowLeft'],
  ['right', 'ArrowRight'],
  ['return', 'Enter'],
  ['del', 'Delete'],
])

/** The extra keys of some keyboards, as a press names them: `MediaPlayPause`,
 *  `BrowserBack`. */
const EXTRA_KEY = /^(?:Audio|Browser|Launch|Media)[A-Z]\w*$/

/** The key as this file knows it; null for a word that is none (`Mod+Upp`),
 *  which no press would ever match. */
function keyToken(written: string): string | null {
  if (isAlphanumericToken(written)) return written.toUpperCase()
  if ([...written].length === 1) return written
  const named = KEY_NAMES.get(written.toLowerCase())
  return named ?? (EXTRA_KEY.test(written) ? written : null)
}

/** How each token prints. Modifiers differ per platform; keys do not. */
const KEY_LABELS: Record<string, string> = {
  Escape: 'esc',
  Enter: '↵',
  Tab: 'tab',
  Space: 'space',
  Backspace: '⌫',
  Delete: 'del',
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
}

export function shortcutPlatform(): Platform {
  if (typeof navigator === 'undefined') return 'other'
  return /Mac|iPhone|iPad|iPod/.test(navigator.userAgent) ? 'mac' : 'other'
}

/** A letter or digit is compared case-insensitively; anything else is a key
 *  value in its own right (`?`, `,`, `/`). */
function isAlphanumericToken(key: string): boolean {
  return /^[A-Za-z0-9]$/.test(key)
}

function isNamedToken(key: string): boolean {
  return Object.hasOwn(NAMED_KEYS, key)
}

/**
 * Punctuation carries its own shift state: `?` IS shift and slash on a US
 * layout and an unshifted key elsewhere, so comparing the shift flag would
 * make the binding layout-dependent. `Shift+/` stays available for anyone who
 * means the physical chord.
 */
function isPunctuationToken(key: string): boolean {
  return !isAlphanumericToken(key) && !isNamedToken(key)
}

/** A sequence binding is chords separated by a space: `G C` is G, then C. */
export function isSequence(binding: string): boolean {
  return splitSequence(binding).length > 1
}

export function splitSequence(binding: string): string[] {
  return binding.split(' ').filter((chord) => chord !== '')
}

/**
 * A chord that would type a character: a letter, digit or punctuation key
 * with no modifier, or with Shift alone (`Shift+W` still types a W). Such a
 * key fires under people's hands from any surface whose focus target is not
 * literally a field, and it collides with whatever a page's own widgets do
 * with the same letter, so nothing may bind one. A named key (`Escape`,
 * `Enter`, `F2`) is not a character and may stay bare. For a sequence the
 * first chord decides: `Ctrl+G C` is armed by a modifier, `Q L` is not.
 */
export function isBareKey(binding: string): boolean {
  const first = splitSequence(binding)[0]
  const parsed = first === undefined ? null : parseBinding(first)
  if (!parsed) return false
  const modified = parsed.mod || parsed.meta || parsed.ctrl || parsed.alt
  return !modified && parsed.key.length === 1
}

/** Every chord of a binding parsed, single chords included; null if any fails. */
export function parseSequence(binding: string): ParsedBinding[] | null {
  const chords = splitSequence(binding).map(parseBinding)
  if (chords.length === 0 || chords.some((chord) => chord === null)) return null
  return chords as ParsedBinding[]
}

export function parseBinding(binding: string): ParsedBinding | null {
  if (isSequence(binding)) return null
  const tokens = binding.split('+').filter((token) => token !== '')
  const last = tokens.pop()
  // Also null for a modifier in the key's place (`Mod+Shift`).
  const key = last === undefined ? null : keyToken(last)
  if (key === null) return null
  const parsed: ParsedBinding = {
    mod: false,
    meta: false,
    ctrl: false,
    alt: false,
    shift: false,
    key,
  }
  for (const token of tokens) {
    if (!(MODIFIERS as readonly string[]).includes(token)) return null
    if (token === 'Mod') parsed.mod = true
    if (token === 'Cmd') parsed.meta = true
    if (token === 'Ctrl') parsed.ctrl = true
    if (token === 'Alt') parsed.alt = true
    if (token === 'Shift') parsed.shift = true
  }
  return parsed
}

export type ModifierState = {
  meta: boolean
  ctrl: boolean
  alt: boolean
  shift: boolean
}

/** `Mod` resolved: the modifier each platform's own menus use. */
function resolveModifiers(
  parsed: ParsedBinding,
  platform: Platform,
): ModifierState {
  const mac = platform === 'mac'
  return {
    meta: parsed.meta || (parsed.mod && mac),
    ctrl: parsed.ctrl || (parsed.mod && !mac),
    alt: parsed.alt,
    shift: parsed.shift,
  }
}

/** The keys that are held for a single chord; null when it doesn't parse. */
export function modifiersOf(
  binding: string,
  platform: Platform,
): ModifierState | null {
  const parsed = parseBinding(binding)
  return parsed && resolveModifiers(parsed, platform)
}

export type KeyEventLike = Pick<
  KeyboardEvent,
  'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'
> & { code?: string }

/**
 * Where each unshifted US punctuation key sits, by `KeyboardEvent.code`. A
 * layout can move the character or make it a dead key (Brazilian-Pro reports
 * `Dead` for the backquote key, ABNT2 puts `'` there), so a punctuation chord
 * also fires from the physical key, the way editors resolve Ctrl+`.
 */
const PHYSICAL_CODES: Record<string, string> = {
  '`': 'Backquote',
  '-': 'Minus',
  '=': 'Equal',
  '[': 'BracketLeft',
  ']': 'BracketRight',
  '\\': 'Backslash',
  ';': 'Semicolon',
  "'": 'Quote',
  ',': 'Comma',
  '.': 'Period',
  '/': 'Slash',
}

const SHIFTED_PUNCTUATION: Record<string, string> = {
  '`': '~',
  '-': '_',
  '=': '+',
  '[': '{',
  ']': '}',
  '\\': '|',
  ';': ':',
  "'": '"',
  ',': '<',
  '.': '>',
  '/': '?',
}

/** The key a shifted character is printed on. */
const UNSHIFTED = Object.fromEntries(
  Object.entries(SHIFTED_PUNCTUATION).map(([key, shifted]) => [shifted, key]),
)

const BRACKETS = ['[', ']', '{', '}']

export function bindingMatchesEvent(
  binding: string,
  event: KeyEventLike,
  platform: Platform = shortcutPlatform(),
): boolean {
  const parsed = parseBinding(binding)
  if (!parsed) return false
  const wanted = resolveModifiers(parsed, platform)
  if (wanted.meta !== event.metaKey) return false
  if (wanted.ctrl !== event.ctrlKey) return false
  if (wanted.alt !== event.altKey) return false
  // See isPunctuationToken: the key value already encodes the shift, so `?`
  // matches however the layout produces it. A binding that NAMES Shift means
  // the physical chord, and gets the ordinary comparison.
  if (
    (!isPunctuationToken(parsed.key) || parsed.shift) &&
    wanted.shift !== event.shiftKey
  ) {
    return false
  }
  if (isAlphanumericToken(parsed.key)) {
    if (event.key.toUpperCase() === parsed.key) return true
    // ⌥ on a Mac turns the letter into another character (⌥C is `ç`, ⌥N a
    // dead key), so an Alt chord falls back to the physical key. Only when
    // the layout produced no plain letter or digit: on AZERTY the key that
    // types `a` must stay A, whatever its position says.
    // Digits do so under every modifier: AZERTY types `&` where 1 is printed,
    // and Shift turns 1 into `!`.
    return (
      (wanted.alt || /^\d$/.test(parsed.key)) &&
      event.code !== undefined &&
      !/^[a-z0-9]$/i.test(event.key) &&
      event.code === (/^\d$/.test(parsed.key) ? 'Digit' : 'Key') + parsed.key
    )
  }
  if (isNamedToken(parsed.key)) return event.key === NAMED_KEYS[parsed.key]
  if (event.key === parsed.key) return true
  // A layout with the brackets elsewhere (JIS) says which one was typed. Its
  // position would name the other one.
  if (BRACKETS.includes(event.key) && BRACKETS.includes(parsed.key)) {
    return parsed.shift && event.key === SHIFTED_PUNCTUATION[parsed.key]
  }
  // A layout can produce the shifted character without reporting Shift.
  // Keep that character's shortcut: Alt+} must not fall back to Alt+].
  if (!parsed.shift && event.key === SHIFTED_PUNCTUATION[parsed.key]) {
    return false
  }
  // The physical key says nothing about shift, so that comparison is back on.
  return (
    event.code !== undefined &&
    event.code === PHYSICAL_CODES[parsed.key] &&
    wanted.shift === event.shiftKey
  )
}

/** The word printed between the chords of a sequence; never a key cap. */
export const THEN = 'then'

/**
 * One binding as the caps to print, outermost modifier first. A sequence
 * prints each chord with `THEN` between them: `G C` is `['G', 'then', 'C']`.
 * Letters print uppercase, the way keyboards label them.
 */
export function formatBinding(
  binding: string,
  platform: Platform = shortcutPlatform(),
): string[] {
  if (isSequence(binding)) {
    return splitSequence(binding).flatMap((chord, index) =>
      index === 0
        ? formatBinding(chord, platform)
        : [THEN, ...formatBinding(chord, platform)],
    )
  }
  const parsed = parseBinding(binding)
  if (!parsed) return [binding]
  const mac = platform === 'mac'
  const caps: string[] = []
  // ⌃ and ⌥ precede ⌘ the way macOS menus spell a chord (⌃⌘C); ⇧ keeps
  // its place after ⌘ so ⇧⌘O still reads as the ⌘O family.
  if (parsed.ctrl) caps.push(mac ? '⌃' : 'ctrl')
  if (parsed.alt) caps.push(mac ? '⌥' : 'alt')
  if (parsed.mod) caps.push(mac ? '⌘' : 'ctrl')
  if (parsed.meta) caps.push(mac ? '⌘' : 'meta')
  if (parsed.shift) caps.push(mac ? '⇧' : 'shift')
  caps.push(KEY_LABELS[parsed.key] ?? parsed.key)
  return caps
}

/**
 * The chord two bindings collide on, with `Mod` resolved for the platform:
 * `Cmd+K` and `Mod+K` are the same chord on a Mac and different chords
 * everywhere else, so a conflict check has to be asked about a platform.
 */
export function conflictIdentity(binding: string, platform: Platform): string {
  if (isSequence(binding)) {
    return splitSequence(binding)
      .map((chord) => conflictIdentity(chord, platform))
      .join(' ')
  }
  const parsed = parseBinding(binding)
  if (!parsed) return binding
  const resolved = resolveModifiers(parsed, platform)
  return [
    resolved.meta ? 'meta' : '',
    resolved.ctrl ? 'ctrl' : '',
    resolved.alt ? 'alt' : '',
    // Deliberately NOT the matching rule. `Ctrl+}` and `Ctrl+Shift+]` match
    // differently, but one keystroke fires both, and so it is with `?`, which
    // matches with or without Shift: they have to collide here.
    resolved.shift || parsed.key in UNSHIFTED ? 'shift' : '',
    UNSHIFTED[parsed.key] ?? parsed.key,
  ].join('+')
}

/**
 * Chords the browser keeps for itself, as window and tab management.
 *
 * This is where a desktop app's shortcut table stops porting to a page: an
 * Electron shell can claim ⌘W or ⌘T before the web contents see them, and a
 * tab cannot. A binding listed here would show up in the shortcut overlay and
 * then do nothing, which is worse than having no shortcut at all, so the
 * registry's own test refuses one.
 *
 * Reservation is per-platform, because the chord is: `Ctrl+N` opens a window
 * on Windows and Linux and is an ordinary free chord on a Mac, where the same
 * menu item is ⌘N. Written with `Mod` so each entry covers whichever modifier
 * the platform's own menus use.
 */
export const BROWSER_RESERVED: readonly string[] = [
  'Mod+W',
  'Mod+T',
  'Mod+N',
  'Mod+Q',
  // Print is the odd one out: the page does receive it and could preventDefault
  // it. It is listed because taking Print away from the reader is its own kind
  // of broken, not because the keystroke never arrives.
  'Mod+P',
  'Mod+Shift+W',
  'Mod+Shift+N',
  'Mod+Shift+T',
  // Tab selection by number, which is the shortcut a tabbed app reaches for
  // first and the one a page is least likely to receive.
  ...Array.from({ length: 9 }, (_, index) => `Mod+${index + 1}`),
]

/**
 * Reserved on macOS only, where the browser's own menus sit on Command and
 * the equivalent chord is free on Windows and Linux. `Mod+,` is the trap
 * worth naming: it is the obvious chord for a settings screen and it opens
 * Chrome's own preferences.
 */
export const MAC_RESERVED: readonly string[] = ['Mod+,', 'Mod+[', 'Mod+]']

export function isBrowserReserved(
  binding: string,
  platform: Platform,
): boolean {
  const reserved = [
    ...BROWSER_RESERVED,
    ...(platform === 'mac' ? MAC_RESERVED : []),
  ]
  const identities = new Set(
    reserved.map((entry) => conflictIdentity(entry, platform)),
  )
  return splitSequence(binding).some((chord) =>
    identities.has(conflictIdentity(chord, platform)),
  )
}

/** The digit a keystroke carries, for shortcuts that select by position. */
export function digitFromEvent(event: KeyEventLike): string | null {
  if (/^[1-9]$/.test(event.key)) return event.key
  // ⌥1 on a Mac reports `¡`, ⇧1 `!` and AZERTY `&`; the digit row is still the
  // digit row, for a chord.
  const chord = event.altKey || event.ctrlKey || event.metaKey
  const physical = chord ? /^Digit([1-9])$/.exec(event.code ?? '') : null
  return physical ? physical[1] : null
}
