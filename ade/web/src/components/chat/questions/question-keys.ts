/**
 * Which keystroke picks which option of the question above a composer.
 *
 * The rules are T3 Code's (`ComposerPendingUserInputPanel.tsx`,
 * https://github.com/pingdotgg/t3code, MIT, Copyright (c) 2026 T3 Tools Inc.),
 * without its Control+digit on a Mac and Alt+digit elsewhere, which go to
 * workspaces here. And a bare digit picks only with the focus in the question:
 * elsewhere it may be the first letter of a message.
 */
import { shortcutPlatform } from '@/lib/keybindings/bindings'

const EDITABLE = [
  'input',
  'textarea',
  'select',
  '[contenteditable=""]',
  '[contenteditable="true"]',
  '[contenteditable="plaintext-only"]',
  '[role="textbox"]',
].join(',')

/** Surfaces that take the keys for themselves. */
const POPUPS =
  '[role="dialog"], [role="alertdialog"], [aria-modal="true"], [role="menu"], [role="listbox"], [role="combobox"], [data-slot$="popup"]'

const CHAT = '[data-chat-session-id]'
const PANEL = '[data-question-panel]'

const elementOf = (target: EventTarget | null): Element | null =>
  target instanceof Element ? target : null

/** Whether the keystroke types, also inside an open shadow root. */
function isEditable(target: Element): boolean {
  let element = target
  while (element.shadowRoot?.activeElement) {
    element = element.shadowRoot.activeElement
  }
  return element.closest(EDITABLE) !== null
}

/** Whether `target` is the text field under `chat`'s transcript: its composer,
 *  whichever editor that is. */
export function isAnswerBox(
  target: EventTarget | null,
  chat: Element | null,
): boolean {
  const field = elementOf(target)?.closest(EDITABLE)
  return Boolean(
    chat && field?.closest('footer') && field.closest(CHAT) === chat,
  )
}

/** Whether `target` is in what a question replaces: the box of `chat` and its
 *  buttons, not what stands around it or under a reply. */
export function isInComposer(
  target: EventTarget | null,
  chat: Element | null,
): boolean {
  const shell = elementOf(target)?.closest('.composer-shell')
  return Boolean(chat && shell?.closest(CHAT) === chat)
}

/** Whether `target` is in the question or the notice above the box of `chat`. */
export function isAboveBox(
  target: EventTarget | null,
  chat: Element | null,
): boolean {
  const banner = elementOf(target)?.closest('[data-slot="composer-banner"]')
  return Boolean(chat && banner?.closest(CHAT) === chat)
}

/** Whether `target` is in the question that `chat` shows. */
function isInQuestion(target: Element, chat: Element): boolean {
  return target.closest(PANEL)?.closest(CHAT) === chat
}

/** Whether the composer has a menu open (`@`, `/`), which takes the keys. */
export function picksFromMenu(event: KeyboardEvent): boolean {
  return elementOf(event.target)?.closest('[aria-activedescendant]') != null
}

/** Whether `target` is where `chat`'s composer picks its files. */
export function isFileInputOf(
  target: EventTarget | null,
  chat: Element | null,
): boolean {
  return (
    target instanceof HTMLInputElement &&
    target.type === 'file' &&
    chat !== null &&
    target.closest(CHAT) === chat
  )
}

/**
 * Option with a digit of the number row picks while the caret is in the
 * answer, on a Mac. An Option+digit that types a plain character on this layout
 * (UK `#`, German `[`) keeps typing it. Elsewhere Alt+digit goes to a
 * workspace, also from the composer (`workspace.selectByIndex`).
 */
function digitWhileTyping(event: KeyboardEvent): number | null {
  if (shortcutPlatform() !== 'mac' || /^[!-/:-~]$/.test(event.key)) return null
  if (!event.altKey || event.metaKey || event.shiftKey || event.ctrlKey) {
    return null
  }
  const digit = /^Digit([1-9])$/.exec(event.code)
  return digit ? Number(digit[1]) : null
}

/** The option (from 1) a keystroke picks for `chat`'s question, or `null`. */
export function optionPicked(
  event: KeyboardEvent,
  chat: Element | null,
): number | null {
  if (event.defaultPrevented || event.isComposing) return null
  const target = elementOf(event.target)
  if (!target || !chat || chat.closest('[inert]')) return null
  if (isAnswerBox(target, chat)) return digitWhileTyping(event)
  if (event.metaKey || event.ctrlKey || event.altKey) return null
  if (isEditable(target) || target.closest(POPUPS)) return null
  if (!isInQuestion(target, chat)) return null
  return /^[1-9]$/.test(event.key) ? Number(event.key) : null
}

/** Where the focus is, for the keys that pick: in the question, in the box. */
export type OptionKeys = 'question' | 'box' | null

export function optionKeysAt(
  focused: Element | null,
  chat: Element | null,
): OptionKeys {
  if (!focused || !chat) return null
  if (isInQuestion(focused, chat)) return 'question'
  return isAnswerBox(focused, chat) ? 'box' : null
}

/** What the key cap beside option `position` says; `null` = no key picks it. */
export function optionKeyLabel(
  position: number,
  keys: OptionKeys,
): string | null {
  if (keys === 'question') return String(position)
  return keys === 'box' && shortcutPlatform() === 'mac' ? `⌥${position}` : null
}
