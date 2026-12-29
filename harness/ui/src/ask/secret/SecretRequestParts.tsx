/*! @license Copyright (c) 2026 T3 Tools Inc. MIT License, see harness/NOTICE. */

import { Button, Input, ShadcnTextarea, Tooltip, TooltipContent, TooltipTrigger } from '@iii-dev/console-ui'
import { ArrowUpRight, Eye, EyeOff, KeyRound } from '@iii-workers/icons'
import {
  type ClipboardEvent,
  type ComponentProps,
  type DragEvent,
  type ReactNode,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { flushSync } from 'react-dom'
import type { SavedSecret, SecretAsk } from '../../lib/secret-ask'
import { detectPastedSecret, type SecretRequestInput, secretRequestReasonParts } from './secretRequest'

/** The chat a node stands in: the console marks each chat's view with its session. */
export function chatOf(node: Element | null | undefined): Element | null {
  return node?.closest('[data-chat-session-id]') ?? null
}

type FillSecret = (value: string) => boolean

/** What the card says to a file; `field` when its text could go into one. */
export const noFile = (field: boolean) => `A file can't go in here.${field ? ' Open it and paste its text.' : ''}`

/** What becomes of a file, or a spreadsheet's cells, let go on the card. */
export interface FileTaker {
  readonly refuse: () => void
  readonly fill: FillSecret
}

/**
 * Takes a key pasted into the message box of the same chat; `fill` says if it
 * took the value. Only when the whole paste is one known kind of key, and
 * before the message box sees it, so the key never gets into the draft. "Paste
 * as text" leaves it to the message box.
 */
export function useSecretRequestPasteTarget(card: { readonly current: Element | null }, fill: FillSecret) {
  const asTextUntil = useRef(0)
  const take = useEffectEvent((event: globalThis.ClipboardEvent) => {
    const target = event.target
    if (Date.now() < asTextUntil.current) return
    if (!(target instanceof Element) || !target.closest('.learn-iii-composer')) return
    const chat = chatOf(card.current)
    if (chat === null || chatOf(target) !== chat) return
    const key = detectPastedSecret(event.clipboardData?.getData('text/plain') ?? '')
    if (key === null || !fill(key.value)) return
    event.preventDefault()
    event.stopImmediatePropagation()
  })
  useEffect(() => {
    const onPaste = (event: globalThis.ClipboardEvent) => take(event)
    const onKeyDown = (event: KeyboardEvent) => {
      const v = event.code === 'KeyV' || event.key?.toLowerCase() === 'v'
      if (v) asTextUntil.current = event.shiftKey && (event.metaKey || event.ctrlKey) ? Date.now() + 1000 : 0
    }
    document.addEventListener('keydown', onKeyDown, true)
    document.addEventListener('paste', onPaste, true)
    return () => {
      document.removeEventListener('keydown', onKeyDown, true)
      document.removeEventListener('paste', onPaste, true)
    }
  }, [])
}

/**
 * Keeps files out of the message box: the console attaches a file that is
 * dropped or pasted anywhere in a chat, and a key often comes as a file.
 * Caught at the document, before the chat sees it. `refuse` says so. Cells
 * copied from a spreadsheet are text with a picture of it: `fill` takes the text.
 */
export function useSecretRequestFilesStayOut(
  card: { readonly current: Element | null },
  { enabled, refuse, fill }: FileTaker & { readonly enabled: boolean },
) {
  const take = useEffectEvent((event: globalThis.ClipboardEvent | globalThis.DragEvent) => {
    if (!enabled || !(event.target instanceof Node) || !card.current?.contains(event.target)) return
    const data = 'clipboardData' in event ? event.clipboardData : event.dataTransfer
    if (!data?.types.includes('Files')) return
    // Without this a browser leaves the page to open the file.
    event.preventDefault()
    event.stopImmediatePropagation()
    // A copied file brings its name as text, but never as HTML.
    if (event.type === 'paste' && data.types.includes('text/html')) {
      const text = data.getData('text/plain')
      const cells = text.replace(/\r?\n$/, '')
      if (text !== '' && (cells === '' || fill(cells))) return
    }
    if (event.type === 'drop' || event.type === 'paste') refuse()
  })
  useEffect(() => {
    const listener = (event: globalThis.ClipboardEvent | globalThis.DragEvent) => take(event)
    const types = ['dragenter', 'dragover', 'dragleave', 'drop', 'paste'] as const
    for (const type of types) document.addEventListener(type, listener, true)
    return () => {
      for (const type of types) document.removeEventListener(type, listener, true)
    }
  }, [])
}

/** Takes the focus itself, so that a click beside the field keeps it in the card. */
export function SecretRequestFrame(props: ComponentProps<'form'>) {
  return <form {...props} tabIndex={-1} autoComplete="off" noValidate className="harness-ui-secret" />
}

export function SecretRequestBody(props: { readonly children: ReactNode }) {
  return <div className="harness-ui-secret-body">{props.children}</div>
}

export function SecretRequestAlert(props: { readonly id: string; readonly children: ReactNode }) {
  return (
    <p id={props.id} role="alert" className="harness-ui-secret-alert">
      {props.children}
    </p>
  )
}

/** Who asks, in the card's own words, and the time left. */
export function SecretRequestHeader(props: {
  readonly id: string
  readonly title: string
  readonly children?: ReactNode
}) {
  return (
    <div className="harness-ui-secret-head">
      <KeyRound size={16} aria-hidden className="harness-ui-secret-key" />
      <p id={props.id} dir="auto" className="harness-ui-secret-title">
        {props.title}
      </p>
      {props.children}
    </div>
  )
}

/**
 * What the agent says it needs and why, set off as a quote: these are its
 * words, not the card's. A page it names is a link. The label labels
 * `labelFor` when the card has one main input.
 */
export function SecretRequestReason(props: {
  readonly id: string
  readonly item: SecretAsk
  readonly labelFor: string | undefined
}) {
  const { item } = props
  const reason = secretRequestReasonParts(item)
  return (
    <figure id={props.id} className="harness-ui-secret-quote">
      {/* No agent asked for a card the person opened: these words are the harness's. */}
      {item.forFailedCall ? null : <figcaption className="harness-ui-secret-note">In its own words:</figcaption>}
      <blockquote>
        {props.labelFor === undefined ? (
          <p dir="auto" className="harness-ui-secret-asked">
            {item.label}
          </p>
        ) : (
          <label dir="auto" htmlFor={props.labelFor} className="harness-ui-secret-asked">
            {item.label}
          </label>
        )}
        <p dir="auto">
          {reason.before}
          {reason.link !== null ? <HostLink href={reason.link.href} host={reason.link.host} /> : null}
          {reason.after}
        </p>
      </blockquote>
    </figure>
  )
}

/** The host as a text link inside the reason; the full address shows on hover and focus. */
function HostLink(props: { readonly href: string; readonly host: string }) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <a href={props.href} target="_blank" rel="noopener noreferrer" className="harness-ui-secret-link">
            {props.host}
            <ArrowUpRight size={16} aria-hidden />
          </a>
        }
      />
      <TooltipContent side="bottom">{props.href}</TooltipContent>
    </Tooltip>
  )
}

const LINE_BREAK = /\r\n?|\n/

/** What stands at an end of the value and is easy to paste along: spaces and line breaks. */
function strayEnds(value: string): string | null {
  if (value.trim() === '') return null
  const name = (stray: string) => (LINE_BREAK.test(stray) ? 'a line break' : 'a space')
  const start = /^\s+/.exec(value)?.[0]
  const end = /\s+$/.exec(value)?.[0]
  const said = [start && `starts with ${name(start)}`, end && `ends with ${name(end)}`].filter(Boolean)
  return said.length > 0 ? `It ${said.join(' and ')}.` : null
}

/**
 * React writes what a field holds into its `value` attribute as well (a
 * textarea's into its content), through `defaultValue`. There anything that
 * reads the page's markup finds it. The field itself needs neither.
 */
function keepOutOfMarkup(field: HTMLInputElement | HTMLTextAreaElement) {
  field.defaultValue = ''
  Object.defineProperty(field, 'defaultValue', { configurable: true, get: () => '', set: () => {} })
}

export function SecretRequestField(props: {
  readonly id: string
  readonly input: SecretRequestInput
  readonly label: string | undefined
  readonly value: string
  readonly disabled: boolean
  readonly invalid: boolean
  readonly describedBy: string
  /** A saved secret of the same name, while the field is empty. */
  readonly offer?: SavedSecret
  readonly onChoose?: () => void
  readonly onChange: (value: string) => void
}) {
  const { input, value, offer, onChange } = props
  const [revealed, setRevealed] = useState(false)
  const inputRef = useRef<HTMLInputElement>(null)
  const linesRef = useRef<HTMLTextAreaElement>(null)
  const masked = input.secret && !revealed
  const lines = value.split(LINE_BREAK).length
  // Shown, a value that had line breaks stays in the large field while it is
  // edited, also once the last break is gone: a swap would lose the caret.
  const [large, setLarge] = useState(false)
  const showLines = !masked && (large || lines > 1)
  const hideLines = masked && lines > 1

  useLayoutEffect(() => {
    const field = showLines ? linesRef.current : inputRef.current
    if (!field) return
    keepOutOfMarkup(field)
    // A password field that leaves the page with text in it can prompt to save a login.
    return () => {
      field.value = ''
    }
  }, [showLines])

  const currentField = () => linesRef.current ?? inputRef.current
  /** `change`, with the focus kept when it swaps the small field and the large one. */
  const keepingFocus = (change: () => void) => {
    const field = currentField()
    const focused = field !== null && field.ownerDocument.activeElement === field
    flushSync(change)
    if (focused && currentField() !== field) currentField()?.focus()
  }
  const toggleRevealed = () => {
    const field = inputRef.current
    const start = field?.selectionStart ?? null
    const end = field?.selectionEnd ?? null
    keepingFocus(() => {
      setRevealed((current) => !current)
      setLarge(masked && lines > 1)
    })
    if (lines > 1 || field !== inputRef.current) return
    // After a click changes a focused input's type, Chromium moves the caret to the
    // start unless the new type is laid out before the selection is restored.
    field?.getBoundingClientRect()
    field?.setSelectionRange(start, end)
  }
  // An input of one line drops the breaks of what is pasted or dropped into
  // it, and with them a certificate or an SSH key.
  const takeLines = (event: ClipboardEvent | DragEvent, data: DataTransfer | null) => {
    const text = data?.getData('text/plain') ?? ''
    const field = inputRef.current
    if (!field || props.disabled || (!hideLines && !LINE_BREAK.test(text))) return
    event.preventDefault()
    if (text === '') return
    const start = hideLines ? 0 : (field.selectionStart ?? value.length)
    const end = hideLines ? value.length : (field.selectionEnd ?? value.length)
    keepingFocus(() => {
      setLarge(!masked)
      onChange(value.slice(0, start) + text + value.slice(end))
    })
  }
  const common = {
    id: props.id,
    autoComplete: 'off',
    autoCorrect: 'off',
    autoCapitalize: 'off',
    spellCheck: false,
    'data-1p-ignore': true,
    'data-lpignore': 'true',
    'data-bwignore': true,
    placeholder: input.placeholder,
    disabled: props.disabled,
    'aria-invalid': props.invalid || undefined,
    'aria-required': !input.optional,
    'aria-describedby': `${props.id}-variable ${input.secret ? '' : `${props.id}-open `}${props.describedBy}`,
  }
  const strays = strayEnds(value)
  // The console's recording of sessions leaves out what has this class.
  const control = (
    <div className="harness-ui-secret-field ph-no-capture" data-lines={showLines || undefined}>
      {showLines ? (
        <ShadcnTextarea
          {...common}
          ref={linesRef}
          rows={4}
          value={value}
          onChange={(event) => onChange(event.currentTarget.value)}
          // Enter makes a line here, so saving takes the modifier.
          onKeyDown={(event) => {
            if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return
            event.preventDefault()
            event.currentTarget.form?.requestSubmit()
          }}
        />
      ) : (
        <Input
          {...common}
          ref={inputRef}
          // A CSS-masked text field still exposes its value to screen readers,
          // so a hidden value of several lines isn't in the page at all.
          type={masked && !hideLines ? 'password' : 'text'}
          readOnly={hideLines}
          value={hideLines ? `${lines} lines, hidden` : value}
          onChange={onChange}
          onPaste={(event) => takeLines(event, event.clipboardData)}
          onDrop={(event) => takeLines(event, event.dataTransfer)}
          onKeyDown={(event) => {
            if (!hideLines || (event.key !== 'Backspace' && event.key !== 'Delete')) return
            event.preventDefault()
            onChange('')
          }}
        />
      )}
      {input.secret ? (
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          className="harness-ui-secret-show"
          aria-label={`Show ${input.label}`}
          aria-pressed={revealed}
          disabled={props.disabled}
          // Keep focus, and the caret, in the input.
          onMouseDown={(event) => event.preventDefault()}
          onClick={toggleRevealed}
        >
          {revealed ? <EyeOff size={16} aria-hidden /> : <Eye size={16} aria-hidden />}
        </Button>
      ) : null}
    </div>
  )
  return (
    <div className="harness-ui-secret-input">
      {props.label === undefined ? null : (
        <label htmlFor={props.id} className="harness-ui-secret-label">
          {props.label}
        </label>
      )}
      {control}
      <p id={`${props.id}-variable`} className="harness-ui-secret-note">
        Goes into <code>{input.key}</code>
      </p>
      {offer === undefined || props.disabled ? null : (
        <p className="harness-ui-secret-note">
          <button type="button" className="harness-ui-ask-more" onClick={props.onChoose}>
            Use the saved {offer.name}
          </button>{' '}
          ({offer.place})
        </p>
      )}
      {input.secret ? null : (
        <p id={`${props.id}-open`} className="harness-ui-secret-terms">
          Not hidden: the agent may see this.
        </p>
      )}
      {strays !== null && !props.disabled ? (
        <p role="status" className="harness-ui-secret-note">
          {strays}{' '}
          <button type="button" className="harness-ui-ask-more" onClick={() => onChange(value.trim())}>
            Remove it
          </button>
        </p>
      ) : null}
    </div>
  )
}

/** In a field's place: the saved secret the person chose for it. Its value is
 *  neither here nor anywhere else in the page. */
export function SecretRequestSaved(props: {
  readonly id: string
  readonly input: SecretRequestInput
  readonly label: string | undefined
  readonly saved: SavedSecret
  readonly disabled: boolean
  readonly describedBy: string
  readonly onType: () => void
}) {
  const { id, input, saved } = props
  return (
    <div className="harness-ui-secret-input">
      {props.label === undefined ? null : <p className="harness-ui-secret-label">{props.label}</p>}
      <div className="harness-ui-secret-saved">
        <KeyRound size={16} aria-hidden />
        <p id={`${id}-saved`}>
          Your saved <code>{saved.name}</code>, {saved.place}
        </p>
        <Button
          id={id}
          type="button"
          size="sm"
          variant="ghost"
          disabled={props.disabled}
          aria-describedby={`${id}-saved ${id}-variable ${props.describedBy}`}
          onClick={props.onType}
        >
          Type it instead
        </Button>
      </div>
      <p id={`${id}-variable`} className="harness-ui-secret-note">
        Goes into <code>{input.key}</code>
      </p>
    </div>
  )
}
