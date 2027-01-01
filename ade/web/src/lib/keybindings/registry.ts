/**
 * Every keyboard shortcut the console has, in one list.
 *
 * The point of a registry is that nothing else gets to hold this knowledge:
 * the shortcut overlay is generated from it, the command palette reads a row's
 * chord from it, and the global key handler dispatches from it. A shortcut
 * that is not here does not exist, and one that is here cannot be documented
 * wrong.
 *
 * `scope` says who dispatches, not who may press: a `palette` binding is live
 * only while the palette owns the keyboard, so it is documented here and
 * handled there. Only `global` reaches the window listener.
 */

import {
  bindingMatchesEvent,
  conflictIdentity,
  digitFromEvent,
  formatBinding,
  isBareKey,
  isBrowserReserved,
  isSequence,
  type KeyEventLike,
  type Platform,
  parseBinding,
  parseSequence,
  shortcutPlatform,
  splitSequence,
} from './bindings'
import { ownKeysFor } from './own-keys'

export type { Platform }

export type KeybindingScope = 'global' | 'palette'

export type KeybindingActionId =
  | 'palette.toggle'
  | 'app.settings'
  | 'app.shortcuts'
  | 'chat.new'
  | 'chat.next'
  | 'chat.previous'
  | 'chat.selectByIndex'
  | 'chat.undo'
  | 'project.add'
  | 'page.chat'
  | 'page.workers'
  | 'page.traces'
  | 'workspace.selectByIndex'
  | 'workspace.create'
  | 'workspace.next'
  | 'workspace.previous'
  | 'workspace.close'
  | 'panel.split'
  | 'panel.splitLeft'
  | 'panel.next'
  | 'panel.previous'
  | 'palette.next'
  | 'palette.previous'
  | 'palette.cycleFilter'
  | 'palette.pick'
  | 'palette.choose'
  | 'palette.close'

/**
 * One list when the chord is the same everywhere, or a chord per platform
 * when it cannot be: a Mac's free modifier is another platform's window
 * manager (see BROWSER_RESERVED).
 */
export type PlatformBindings =
  | readonly string[]
  | { readonly mac: readonly string[]; readonly other: readonly string[] }

export type KeybindingDefinition = {
  id: KeybindingActionId
  /** What the shortcut does, as the overlay says it. */
  title: string
  /** Heading it sits under in the overlay. */
  group: string
  scope: KeybindingScope
  bindings: PlatformBindings
  /**
   * Whether the shortcut still fires while the caret is in a field. Off by
   * default: a bare `?` typed into the composer is a question mark, not a
   * command. The palette is the deliberate exception, because it is how you
   * leave wherever you are.
   */
  firesWhileTyping?: boolean
  /**
   * Stands down while a dialog has the keyboard, although it fires while
   * typing: what it changes lies behind the dialog.
   */
  outsideDialogs?: boolean
  /** Extra words the palette should match on. */
  keywords?: readonly string[]
  /**
   * Selects by position: the binding stores one representative chord and the
   * shortcut fires for 1 through 9, so the overlay shows a range and no other
   * shortcut may take a digit out from under it.
   */
  digitIndex?: boolean
}

const DIGITS = ['1', '2', '3', '4', '5', '6', '7', '8', '9'] as const

export const KEYBINDINGS: readonly KeybindingDefinition[] = [
  {
    id: 'palette.toggle',
    title: 'Search the ADE',
    group: 'ADE',
    scope: 'global',
    bindings: ['Mod+K'],
    firesWhileTyping: true,
    keywords: ['palette', 'command', 'find', 'jump'],
  },
  // The emacs pair is Mac-only on purpose: ctrl+N opens a browser window on
  // Windows and Linux, where the same menu item is ⌘N on a Mac and ctrl is
  // free. ctrl+P follows it rather than quietly eating Print on one platform
  // and meaning "previous" on the other.
  // Modifier chords, not bare keys: single keys kept firing under people's
  // hands (any surface whose focus target is not literally an input leaks
  // them). The Mod tier is the browser's (see BROWSER_RESERVED), so these sit
  // on the free tier whose `event.key` stays clean on both platforms: Ctrl on
  // a Mac, Alt everywhere else (Option on a Mac mangles the key value, and
  // Ctrl+T/W are the browser's own on Windows and Linux).
  {
    id: 'workspace.selectByIndex',
    title: 'Go to workspace 1–9',
    group: 'Workspace',
    scope: 'global',
    bindings: { mac: ['Ctrl+1'], other: ['Alt+1'] },
    digitIndex: true,
    keywords: ['tab', 'switch', 'workspace'],
  },
  {
    id: 'workspace.create',
    title: 'New workspace',
    group: 'Workspace',
    scope: 'global',
    bindings: { mac: ['Ctrl+T'], other: ['Alt+T'] },
    keywords: ['tab', 'new', 'create'],
  },
  // Workspaces step with the arrows, the way the browser's own tab strip
  // does (⌘⌥←/→ in Chrome and Firefox). Shift is not decoration: ⌃← is
  // "move a Space" on a Mac and Alt+← is Back everywhere else, and a named
  // key keeps its value under any modifier on any layout.
  {
    id: 'workspace.next',
    title: 'Go to next workspace',
    group: 'Workspace',
    scope: 'global',
    bindings: {
      mac: ['Ctrl+Shift+ArrowRight'],
      other: ['Alt+Shift+ArrowRight'],
    },
    keywords: ['tab', 'switch', 'cycle'],
  },
  {
    id: 'workspace.previous',
    title: 'Go to previous workspace',
    group: 'Workspace',
    scope: 'global',
    bindings: {
      mac: ['Ctrl+Shift+ArrowLeft'],
      other: ['Alt+Shift+ArrowLeft'],
    },
    keywords: ['tab', 'switch', 'cycle'],
  },
  {
    id: 'workspace.close',
    title: 'Close workspace',
    group: 'Workspace',
    scope: 'global',
    bindings: { mac: ['Ctrl+W'], other: ['Alt+W'] },
    keywords: ['tab', 'close', 'remove'],
  },
  // Split is the bracket pair: `[` adds a panel on the left, `]` on the
  // right, unshifted on both platforms so neither reads as the other's
  // variant and the key value is the same on every layout. The braces, the
  // same keys with Shift, are the panel tier's other pair: focus moves
  // between panels the way the brackets create them.
  {
    id: 'panel.split',
    title: 'Split panel right',
    group: 'Workspace',
    scope: 'global',
    bindings: { mac: ['Ctrl+]'], other: ['Alt+]'] },
    keywords: ['panel', 'pane', 'column', 'split', 'right'],
  },
  {
    id: 'panel.splitLeft',
    title: 'Split panel left',
    group: 'Workspace',
    scope: 'global',
    bindings: { mac: ['Ctrl+['], other: ['Alt+['] },
    keywords: ['panel', 'pane', 'column', 'split', 'left'],
  },
  // Go-to chords: one press, ⌃⌘ plus the place's initial. The rule is the
  // Command key first: ⌘C is Copy, ⌘W and ⌘T are the browser's, and the
  // ⇧⌘ row is taken too (⇧⌘C inspects, ⇧⌘W closes the window, ⇧⌘T reopens
  // a tab), so ⌃ joins ⌘ and the initial stays. No ⌥: Option turns a
  // letter into another character and is the hardest modifier to read.
  // Elsewhere Alt already carries the workspace keys (Alt+T, Alt+W), so the
  // pages add Shift. They stand down while you type.
  {
    id: 'page.chat',
    title: 'Go to chat',
    group: 'Go to',
    scope: 'global',
    bindings: { mac: ['Ctrl+Cmd+C'], other: ['Alt+Shift+C'] },
    keywords: ['chat', 'conversation', 'go', 'page'],
  },
  {
    id: 'page.workers',
    title: 'Go to workers',
    group: 'Go to',
    scope: 'global',
    bindings: { mac: ['Ctrl+Cmd+W'], other: ['Alt+Shift+W'] },
    keywords: ['workers', 'functions', 'go', 'page'],
  },
  {
    id: 'page.traces',
    title: 'Go to traces',
    group: 'Go to',
    scope: 'global',
    bindings: { mac: ['Ctrl+Cmd+T'], other: ['Alt+Shift+T'] },
    keywords: ['traces', 'spans', 'go', 'page'],
  },
  {
    id: 'panel.next',
    title: 'Go to next panel',
    group: 'Workspace',
    scope: 'global',
    bindings: { mac: ['Ctrl+}'], other: ['Alt+}'] },
    keywords: ['panel', 'pane', 'focus', 'split'],
  },
  {
    id: 'panel.previous',
    title: 'Go to previous panel',
    group: 'Workspace',
    scope: 'global',
    bindings: { mac: ['Ctrl+{'], other: ['Alt+{'] },
    keywords: ['panel', 'pane', 'focus', 'split'],
  },
  {
    id: 'app.settings',
    title: 'Open settings',
    group: 'ADE',
    scope: 'global',
    bindings: { mac: ['Ctrl+,'], other: ['Alt+,'] },
    keywords: ['configuration', 'preferences'],
  },
  // ⌘/ is the chord help menus answer to (Slack, Linear, Notion all open
  // their shortcut sheets on it) and no browser claims it. It fires while
  // typing for the same reason ⌘K does: it is how you ask what the keys are.
  {
    id: 'app.shortcuts',
    title: 'Show keyboard shortcuts',
    group: 'ADE',
    scope: 'global',
    bindings: ['Mod+/'],
    firesWhileTyping: true,
    keywords: ['keys', 'help', 'shortcut', 'reference', 'keyboard'],
  },
  // The chat pair is on the Mod tier: ⌘O opens a folder as a project, and
  // ⇧⌘O opens a new chat. Mod+N would be the obvious chord for a new chat,
  // but every browser opens a new window on it before the page sees the
  // key (see BROWSER_RESERVED), so Shift+O stands in beside its sibling.
  // Both fire while typing: from the composer they are a jump, not a
  // character, the way ⌘K is.
  {
    id: 'project.add',
    title: 'Add folder',
    group: 'Chat',
    scope: 'global',
    bindings: ['Mod+O'],
    firesWhileTyping: true,
    keywords: ['folder', 'directory', 'open', 'working directory'],
  },
  {
    id: 'chat.new',
    title: 'New chat',
    group: 'Chat',
    scope: 'global',
    // One chord, beside its sibling: ⌘O adds a project, ⇧⌘O starts a chat.
    bindings: ['Mod+Shift+O'],
    firesWhileTyping: true,
    keywords: ['conversation', 'session', 'create', 'start'],
  },
  // T3 Code's pair is Mod+Shift+] and [. On a Mac those switch the browser's
  // tabs, as Ctrl+Tab does everywhere, so there the pair sits on the go-to
  // keys' tier (⌃⌘). The digits are the workspaces' own with Shift: ⌘1–9 is the
  // browser's, and ⌃⌘1 and 2 open Safari's sidebars. They all fire while typing:
  // the caret waits in the composer of every chat they open.
  {
    id: 'chat.next',
    title: 'Go to next chat',
    group: 'Chat',
    scope: 'global',
    bindings: { mac: ['Ctrl+Cmd+]'], other: ['Ctrl+Shift+]'] },
    firesWhileTyping: true,
    outsideDialogs: true,
    keywords: ['conversation', 'switch', 'cycle', 'down'],
  },
  {
    id: 'chat.previous',
    title: 'Go to previous chat',
    group: 'Chat',
    scope: 'global',
    bindings: { mac: ['Ctrl+Cmd+['], other: ['Ctrl+Shift+['] },
    firesWhileTyping: true,
    outsideDialogs: true,
    keywords: ['conversation', 'switch', 'cycle', 'up'],
  },
  {
    id: 'chat.selectByIndex',
    title: 'Go to chat 1–9',
    group: 'Chat',
    scope: 'global',
    bindings: { mac: ['Ctrl+Shift+1'], other: ['Alt+Shift+1'] },
    digitIndex: true,
    firesWhileTyping: true,
    outsideDialogs: true,
    keywords: ['conversation', 'switch', 'jump'],
  },
  {
    id: 'chat.undo',
    title: 'Undo the last change to the chat list',
    group: 'Chat',
    scope: 'global',
    bindings: ['Mod+Z'],
    // Only while the list offers it, and a field takes it back on the first
    // letter typed there (`shortcutUndo`).
    firesWhileTyping: true,
    keywords: ['pin', 'archive', 'restore'],
  },
  {
    id: 'palette.next',
    title: 'Next result',
    group: 'Search',
    scope: 'palette',
    bindings: { mac: ['ArrowDown', 'Ctrl+N'], other: ['ArrowDown'] },
  },
  {
    id: 'palette.previous',
    title: 'Previous result',
    group: 'Search',
    scope: 'palette',
    bindings: { mac: ['ArrowUp', 'Ctrl+P'], other: ['ArrowUp'] },
  },
  {
    id: 'palette.cycleFilter',
    title: 'Change filter',
    group: 'Search',
    scope: 'palette',
    bindings: ['Tab', 'Shift+Tab'],
  },
  // ⌃ on a Mac, because ⌘1–9 is the browser's and ⌥ is not used anywhere
  // in the console; Alt elsewhere, where Ctrl+1–9 is the browser's. Inside
  // the palette it opens the Nth row outright.
  {
    id: 'palette.pick',
    title: 'Open result 1–9',
    group: 'Search',
    scope: 'palette',
    bindings: { mac: ['Ctrl+1'], other: ['Alt+1'] },
    digitIndex: true,
  },
  {
    id: 'palette.choose',
    title: 'Open selected result',
    group: 'Search',
    scope: 'palette',
    bindings: ['Enter'],
  },
  {
    id: 'palette.close',
    title: 'Close search',
    group: 'Search',
    scope: 'palette',
    bindings: ['Escape'],
  },
]

const BY_ID = new Map(
  KEYBINDINGS.map((definition) => [definition.id, definition]),
)

export function keybinding(id: KeybindingActionId): KeybindingDefinition {
  const definition = BY_ID.get(id)
  // The id type is closed, so a miss is a registry that lost an entry.
  if (!definition) throw new Error(`unknown keybinding: ${id}`)
  return definition
}

export function resolveBindings(
  bindings: PlatformBindings,
  platform: Platform,
): readonly string[] {
  return Array.isArray(bindings)
    ? bindings
    : (bindings as { mac: readonly string[]; other: readonly string[] })[
        platform
      ]
}

/** The keys an action has now: the person's own, else the default. */
export function bindingsFor(
  id: KeybindingActionId,
  platform: Platform = shortcutPlatform(),
): readonly string[] {
  const definition = keybinding(id)
  // The palette's keys belong to its list, as the arrows do.
  const own =
    definition.scope === 'global' ? ownKeysFor(id, platform) : undefined
  return own ?? resolveBindings(definition.bindings, platform)
}

/** A hover title that teaches the key: `New workspace (t)`, `Close (⇧ W)`. */
export function hoverTitle(
  text: string,
  id: KeybindingActionId,
  platform: Platform = shortcutPlatform(),
): string {
  const binding = bindingsFor(id, platform)[0]
  return binding
    ? `${text} (${formatBinding(binding, platform).join(' ')})`
    : text
}

/**
 * Why a page may not take `binding` for itself, or null when it may: a key
 * that types a character (no modifier, or Shift alone), the console's global
 * keys, every digit, a sequence prefix and the chords the browser owns are
 * all refused. Pages bind what is left: a modifier chord, or a named key.
 */
export function shortcutClaimReason(
  binding: string,
  platform: Platform = shortcutPlatform(),
  /** The action the keys are for, which may have them already. */
  except?: string,
): string | null {
  if (!parseSequence(binding)) return 'it does not parse'
  if (isBareKey(binding)) return 'it has no modifier'
  if (isBrowserReserved(binding, platform)) return 'the browser owns it'
  const identity = conflictIdentity(binding, platform)
  const head = conflictIdentity(splitSequence(binding)[0] ?? binding, platform)
  for (const definition of KEYBINDINGS) {
    if (definition.scope !== 'global' || definition.id === except) continue
    for (const own of bindingsFor(definition.id, platform)) {
      const variants = definition.digitIndex
        ? DIGITS.map((digit) => own.replace(/[1-9]$/, digit))
        : [own]
      for (const variant of variants) {
        const ownIdentity = conflictIdentity(variant, platform)
        if (ownIdentity === identity || ownIdentity === head) {
          return `the ADE uses it for "${definition.title}"`
        }
        if (
          isSequence(variant) &&
          conflictIdentity(splitSequence(variant)[0] ?? variant, platform) ===
            head
        ) {
          return `it starts like "${definition.title}"`
        }
      }
    }
  }
  return null
}

export function matchesKeybinding(
  id: KeybindingActionId,
  event: KeyEventLike,
  platform: Platform = shortcutPlatform(),
): boolean {
  return bindingsFor(id, platform).some(
    (binding) =>
      !isSequence(binding) && bindingMatchesEvent(binding, event, platform),
  )
}

/** The chords of each sequence binding an action has, in order. */
export function sequencesFor(
  id: KeybindingActionId,
  platform: Platform = shortcutPlatform(),
): string[][] {
  return bindingsFor(id, platform).filter(isSequence).map(splitSequence)
}

/**
 * The index a keystroke selects, for a `digitIndex` shortcut: the stored
 * chord's modifiers with the pressed digit swapped in. Returns null when this
 * keystroke is not that shortcut.
 */
export function matchDigitIndex(
  id: KeybindingActionId,
  event: KeyEventLike,
  platform: Platform = shortcutPlatform(),
): number | null {
  if (!keybinding(id).digitIndex) return null
  const digit = digitFromEvent(event)
  if (!digit) return null
  for (const binding of bindingsFor(id, platform)) {
    const parsed = parseBinding(binding)
    if (!parsed || !DIGITS.includes(parsed.key as (typeof DIGITS)[number])) {
      continue
    }
    const candidate = binding.replace(/[1-9]$/, digit)
    if (bindingMatchesEvent(candidate, event, platform)) {
      return Number(digit) - 1
    }
  }
  return null
}

/** Overlay order: groups in first-seen order, entries in registry order. */
export function keybindingGroups(): Array<[string, KeybindingDefinition[]]> {
  const groups = new Map<string, KeybindingDefinition[]>()
  for (const definition of KEYBINDINGS) {
    const bucket = groups.get(definition.group)
    if (bucket) bucket.push(definition)
    else groups.set(definition.group, [definition])
  }
  return [...groups]
}

export type KeybindingConflict = {
  chord: string
  ids: KeybindingActionId[]
}

/**
 * Two shortcuts collide when they share a chord AND a scope: the palette's
 * `Escape` is free to be something else globally, because only one of them is
 * listening at a time.
 */
export function keybindingConflicts(platform: Platform): KeybindingConflict[] {
  const seen = new Map<string, KeybindingActionId[]>()
  // A sequence also claims its prefix: a single key bound to `G` would fire
  // before `G C` ever completed. Sequences may share a prefix with each other.
  const prefixes = new Map<string, KeybindingActionId[]>()
  const claim = (
    map: Map<string, KeybindingActionId[]>,
    chord: string,
    id: KeybindingActionId,
  ) => {
    const bucket = map.get(chord)
    if (!bucket) map.set(chord, [id])
    else if (!bucket.includes(id)) bucket.push(id)
  }
  for (const definition of KEYBINDINGS) {
    for (const binding of resolveBindings(definition.bindings, platform)) {
      // A digit-index row occupies all nine digits, not just the one it
      // stores, or something else could claim `5` and both would fire.
      const variants = definition.digitIndex
        ? DIGITS.map((digit) => binding.replace(/[1-9]$/, digit))
        : [binding]
      for (const variant of variants) {
        const chord = `${definition.scope}:${conflictIdentity(variant, platform)}`
        claim(seen, chord, definition.id)
        if (isSequence(variant)) {
          const head = splitSequence(variant)[0] ?? variant
          const prefix = `${definition.scope}:${conflictIdentity(head, platform)}`
          claim(prefixes, prefix, definition.id)
        }
      }
    }
  }
  for (const [chord, ids] of prefixes) {
    if (!seen.has(chord)) continue
    for (const id of ids) claim(seen, chord, id)
  }
  return [...seen]
    .filter(([, ids]) => ids.length > 1)
    .map(([chord, ids]) => ({ chord, ids }))
}
