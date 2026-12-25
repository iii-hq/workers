/**
 * Which keystroke picks which option of the question above a composer.
 *
 * The rules are T3 Code's (`ComposerPendingUserInputPanel.tsx`,
 * https://github.com/pingdotgg/t3code, MIT, Copyright (c) 2026 T3 Tools Inc.),
 * with panes in place of its side chat, and without its Control+digit on a
 * Mac and Alt+digit elsewhere, which go to workspaces here.
 */
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { paneRootOf } from '@/lib/pane-focus'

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
 * Whether a bare key pressed at `target` is for `chat`'s question: pressed
 * inside that chat or elsewhere in its pane, or nowhere in particular while no
 * other question on screen could be meant.
 */
function isForChat(target: Element, chat: Element): boolean {
  const pressedIn = target.closest(CHAT)
  if (pressedIn) return pressedIn === chat
  const pane = paneRootOf(target)
  if (pane) return pane === paneRootOf(chat)
  const shown = [...document.querySelectorAll(PANEL)].filter(
    (panel) => !panel.closest('[inert]'),
  )
  return shown.length === 1 && shown[0].closest(CHAT) === chat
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
  if (!isForChat(target, chat)) return null
  return /^[1-9]$/.test(event.key) ? Number(event.key) : null
}

/** What the key cap beside option `position` says. */
export function optionKeyLabel(position: number, typing: boolean): string {
  return typing && shortcutPlatform() === 'mac'
    ? `⌥${position}`
    : String(position)
}
