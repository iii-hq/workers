// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

/**
 * A letter or a paste that has no field to go to goes to the chat's composer.
 *
 * It takes only what nobody else wants: the pane used last is the chat's, the
 * caret is in no field, nothing that takes keys has the focus, no dialog or
 * menu is open, and no shortcut of the page has used the key. A part of the
 * page can keep things for itself:
 *
 * - `data-page-keys="1 2 3"`: while it is shown, these keys are its own,
 *   wherever the focus is (a question card's answers).
 * - `aria-keyshortcuts`: the same, only with the focus in it.
 * - `data-private-entry`: a card that asks for a secret; nothing from in it goes
 *   to a composer. While the pane shows its field, or any for a password,
 *   nothing typed or pasted beside it does either: whoever missed the field
 *   would find the secret in a draft, which is saved.
 *
 * A worker's part that says none of this may be older than the rule. While it
 * shows a field for text in the pane, nothing goes to a composer: what the
 * field asks for could be a secret.
 */
import { composersByUse, requestComposerFocus } from '@/lib/composer-insert'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { paneRootOf } from '@/lib/pane-focus'

const FIELDS =
  'input, textarea, select, [contenteditable="true"], [contenteditable="plaintext-only"], [role="textbox"]'
// Not a button or a link: a click leaves the focus on it, and Enter and Space,
// all it wants, are never taken from it.
const TAKES_KEYS = [
  'audio[controls]',
  'video[controls]',
  'iframe',
  '[tabindex]:not([tabindex="-1"], button, a, summary, [role="button"], [role="switch"], [role="checkbox"])',
  ...[
    'application',
    'gridcell',
    'menuitem',
    'option',
    'radio',
    'slider',
    'tab',
    'treeitem',
  ].map((role) => `[role="${role}"]`),
].join()
const PRIVATE = '[data-private-entry]'
const SECRETS = `${PRIVATE} :is(${FIELDS}), input[type="password"]`
/** Fields nobody writes in, such as the one inside a drawn checkbox. */
const NO_TEXT = [
  '[aria-hidden="true"]',
  ...[
    'button',
    'checkbox',
    'color',
    'file',
    'hidden',
    'image',
    'radio',
    'range',
    'reset',
    'submit',
  ].map((type) => `[type="${type}"]`),
].join()
/** What a worker draws (`ScopedExtension`). */
const WORKERS = '[data-iii-ui]'
const WORKERS_FIELDS = `${WORKERS} :is(${FIELDS}):not(select, ${NO_TEXT})`
// Closed ones can stay in the page; only those open or closing count.
const LAYERS =
  '[aria-modal="true"], :is([role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]):is([data-open], [data-ending-style])'

const elements = (event: Event) =>
  event.composedPath().filter((target) => target instanceof Element)

/** Whether the caret is nowhere: a key or a paste that nobody waits for. */
function goesNowhere(event: Event): boolean {
  if (event.defaultPrevented) return false
  const taken = `${FIELDS}, ${TAKES_KEYS}, ${PRIVATE}`
  if (elements(event).some((element) => element.matches(taken))) return false
  return document.querySelector(LAYERS) === null
}

function isClaimed(event: KeyboardEvent): boolean {
  const key = event.key.toUpperCase()
  const names = (value: string | null) =>
    value?.toUpperCase().split(/\s+/).includes(key) ?? false
  return (
    elements(event).some((element) =>
      names(element.getAttribute('aria-keyshortcuts')),
    ) ||
    [...document.querySelectorAll('[data-page-keys]')].some(
      (element) =>
        isShown(element) && names(element.getAttribute('data-page-keys')),
    )
  )
}

function isShown(element: Element): boolean {
  return element.closest('[inert]') === null && element.checkVisibility()
}

/** Where the person was last. A click on a bare spot of a pane leaves the
    focus on its root, or on the page. */
let lastPane: HTMLElement | null = null
const notePane = (event: Event) => {
  lastPane = paneRootOf(event.target) ?? lastPane
}

/**
 * The composer an event that goes nowhere is for: the one used last, of those
 * on screen that take text, in the pane the person is in. Another pane's page
 * has keys of its own, and what is typed there is not for the chat.
 */
export function composerFor(
  event: Event,
): { id: string; field: HTMLElement } | null {
  if (!goesNowhere(event)) return null
  const pane =
    paneRootOf(event.target) ??
    (lastPane?.isConnected && isShown(lastPane) ? lastPane : null)
  const asked = [
    ...(pane ?? document).querySelectorAll(`${SECRETS}, ${WORKERS_FIELDS}`),
  ]
  // A chat can be part of a worker's page: its own box asks for nothing, but a
  // worker's control in that box can.
  const isWorkers = (field: Element) =>
    field.closest(`${WORKERS}, [data-composer-id]`)?.matches(WORKERS)
  const isAsking = (field: Element) =>
    isShown(field) && (field.matches(SECRETS) || isWorkers(field))
  if (asked.some(isAsking)) return null
  for (const id of composersByUse()) {
    const field = document.querySelector<HTMLElement>(
      `[data-composer-id="${CSS.escape(id)}"] [contenteditable="true"]`,
    )
    if (!field || !isShown(field)) continue
    if (pane && !pane.contains(field)) continue
    return { id, field }
  }
  return null
}

function takeCaret(event: Event): HTMLElement | null {
  const composer = composerFor(event)
  if (!composer) return null
  requestComposerFocus(composer.id, { atEnd: true })
  return composer.field.contains(document.activeElement) ? composer.field : null
}

/** A key that writes something. Space scrolls what the person reads. AltGr,
    and Option on a Mac, write characters such as @. */
function writes(event: KeyboardEvent): boolean {
  if (event.isComposing || event.keyCode === 229) return false
  if (!/^\S$/u.test(event.key) || event.metaKey) return false
  if (event.getModifierState('AltGraph')) return true
  return !event.ctrlKey && (!event.altKey || shortcutPlatform() === 'mac')
}

function onKeyDown(event: KeyboardEvent): void {
  if (!writes(event) || isClaimed(event)) return
  // The key itself is left alone: with the caret moved, the browser writes it.
  takeCaret(event)
}

function onPaste(event: ClipboardEvent): void {
  const { clipboardData } = event
  if (!clipboardData) return
  if (!clipboardData.getData('text/plain') && clipboardData.files.length === 0)
    return
  const field = takeCaret(event)
  if (!field) return
  event.preventDefault()
  // The composer knows best what to do with text, pictures and chips.
  field.dispatchEvent(
    new ClipboardEvent('paste', {
      clipboardData,
      bubbles: true,
      cancelable: true,
    }),
  )
}

/**
 * Hear a key behind every other listener of the page, whenever that came: each
 * event puts this one at the end of the line again. Returns the end of it.
 */
export function onLastKeyDown(
  listener: (event: KeyboardEvent) => void,
): () => void {
  const last = () => {
    window.removeEventListener('keydown', listener)
    window.addEventListener('keydown', listener)
  }
  window.addEventListener('keydown', last, true)
  return () => {
    window.removeEventListener('keydown', last, true)
    window.removeEventListener('keydown', listener)
  }
}

/** Listen on this page; returns the end of it. */
export function typeToCompose(): () => void {
  const off = onLastKeyDown(onKeyDown)
  window.addEventListener('paste', onPaste)
  window.addEventListener('pointerdown', notePane, true)
  window.addEventListener('focusin', notePane, true)
  return () => {
    off()
    lastPane = null
    window.removeEventListener('pointerdown', notePane, true)
    window.removeEventListener('focusin', notePane, true)
    window.removeEventListener('paste', onPaste)
  }
}
