/**
 * Inputs (design §6.4): Button, IconButton, TextField, Switch, Segmented, Chip, Checkbox. Switch, Checkbox
 * and Segmented show the person's change at once (outside list templates, where one node draws every row)
 * until the script answers; a TextField's text is the host's, per the text handshake.
 */

import {
  type ChangeEvent,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
} from 'react'
import { Spinner } from './content'
import {
  chipColor,
  common,
  hueColor,
  hueText,
  Icon,
  ItemContext,
  mix,
  subscribed,
  TopCardContext,
  toneColor,
  useFire,
  useHold,
  useHost,
  usePress,
} from './core'
import { keysText } from './keys'
import type { NodeComponent, NodeProps } from './node'

/** A Button's `keys` as this system writes them, on a computer alone: a phone and a tablet draw none. */
function useKeysText(keys: string | null): string | null {
  const host = useHost()
  const { platform, windowClass } = useSyncExternalStore(host.subscribe, host.getState, host.getState).env
  if (keys === null) return null
  const mouse = !globalThis.matchMedia?.('(hover: none)').matches
  const computer = platform === 'macos' || (platform === 'web' && windowClass === 'wide' && mouse)
  const mac = platform === 'macos' || /Mac/.test(globalThis.navigator?.platform ?? '')
  return computer ? keysText(keys, mac) : null
}

function Button({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const node = p.node
  const enabled = p.bool('enabled')
  const loading = p.bool('loading')
  const small = p.bool('small')
  const text = p.str('text')
  const icon = p.str('icon')
  const trailing = p.str('trailingIcon')
  const long = subscribed(p, 'longPress') ? () => fire(node, 'longPress') : null
  const on = enabled && !loading
  const press = usePress(() => fire(node, 'press'), long, { enabled: on })
  const { held, handlers } = useHold(subscribed(p, 'hold') ? (phase) => fire(node, 'hold', [phase]) : null, press, {
    enabled: on,
  })
  const keys = useKeysText(p.str('keys'))
  const attrs = common(p, parent, 'nui-button nui-natural', undefined, { padding: 'outside' })
  return (
    <button
      type="button"
      {...attrs}
      {...handlers}
      data-kind={p.en('kind') ?? 'secondary'}
      data-small={small || undefined}
      data-icon-only={text === null || undefined}
      data-loading={loading || undefined}
      data-holds={subscribed(p, 'hold') || undefined}
      data-held={held || undefined}
      disabled={!enabled && !held}
      aria-busy={loading || undefined}
    >
      {loading ? <Spinner size={14} color="currentColor" /> : icon ? <Icon name={icon} size={small ? 14 : 16} /> : null}
      {text !== null ? (
        <span className={small ? 'nui-t-smallStrong nui-one-line' : 'nui-t-strong nui-one-line'}>{text}</span>
      ) : null}
      {trailing ? <Icon name={trailing} size={14} /> : null}
      {keys ? (
        <span className="nui-button-keys nui-t-idSmall" aria-hidden>
          {keys}
        </span>
      ) : null}
    </button>
  )
}

function IconButton({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const node = p.node
  const enabled = p.bool('enabled')
  const size = p.num('size') ?? 36
  const label = p.str('label') || undefined
  const long = subscribed(p, 'longPress') ? () => fire(node, 'longPress') : null
  const press = usePress(() => fire(node, 'press'), long, { enabled })
  const { held, handlers } = useHold(subscribed(p, 'hold') ? (phase) => fire(node, 'hold', [phase]) : null, press, {
    enabled,
  })
  const attrs = common(
    p,
    parent,
    'nui-icon-button nui-natural',
    { width: size, height: size, color: toneColor(p.en('tone') ?? 'muted') },
    { padding: 'outside' },
  )
  return (
    <button
      type="button"
      {...attrs}
      {...handlers}
      aria-label={attrs['aria-label'] ?? label}
      title={label}
      data-active={p.bool('active') || undefined}
      data-holds={subscribed(p, 'hold') || undefined}
      data-held={held || undefined}
      disabled={!enabled && !held}
    >
      <Icon name={p.str('icon') || 'square'} size={Math.round(size / 2)} />
    </button>
  )
}

/** The app's toggle: 44 × 24, ink when on, the input edge when off, a 20 px thumb in the canvas colour. */
function Toggle({ checked }: { checked: boolean }): ReactNode {
  return (
    <span className="nui-toggle" data-checked={checked || undefined} aria-hidden>
      <span className="nui-toggle-thumb" />
    </span>
  )
}

function Switch({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const scope = useContext(ItemContext)
  const node = p.node
  const checked = p.bool('checked')
  const enabled = p.bool('enabled')
  const label = p.str('label')
  const change = () => {
    if (!enabled) return
    if (!scope) host.setLocal(node.id, 'checked', !checked)
    fire(node, 'change', [!checked])
  }
  const attrs = common(p, parent, label === null ? 'nui-switch nui-natural' : 'nui-switch nui-switch-row')
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      {...attrs}
      aria-label={attrs['aria-label'] ?? label ?? undefined}
      disabled={!enabled}
      onClick={(e) => {
        e.stopPropagation()
        change()
      }}
    >
      {label !== null ? <span className="nui-t-body nui-switch-label">{label}</span> : null}
      <Toggle checked={checked} />
    </button>
  )
}

function Segmented({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const scope = useContext(ItemContext)
  const node = p.node
  const options = p.strs('options') ?? []
  const icons = p.strs('icons')
  const compact = p.bool('compact')
  const selected = Math.min(Math.max(0, p.num('selected') ?? 0), Math.max(0, options.length - 1))
  const choose = (i: number) => {
    if (!scope) host.setLocal(node.id, 'selected', i)
    fire(node, 'select', [i])
  }
  const onKey = (e: KeyboardEvent) => {
    const step = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0
    if (!step || !options.length) return
    e.preventDefault()
    const next = (selected + step + options.length) % options.length
    choose(next)
    const buttons = (e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>('[role="radio"]')
    buttons[next]?.focus()
  }
  return (
    <div
      {...common(p, parent, 'nui-segmented')}
      role="radiogroup"
      data-compact={compact || undefined}
      onKeyDown={onKey}
    >
      <span
        className="nui-segmented-thumb"
        style={{
          width: `calc((100% - 6px) / ${Math.max(1, options.length)})`,
          transform: `translateX(${selected * 100}%)`,
        }}
        aria-hidden
      />
      {options.map((label, i) => (
        // biome-ignore lint/a11y/useSemanticElements: the app's segment, a button carrying the radio role
        <button
          // biome-ignore lint/suspicious/noArrayIndexKey: the options are positional
          key={i}
          type="button"
          role="radio"
          aria-checked={i === selected}
          tabIndex={i === selected ? 0 : -1}
          className="nui-segment"
          data-active={i === selected || undefined}
          onClick={(e) => {
            e.stopPropagation()
            if (i !== selected) choose(i)
          }}
        >
          {icons?.[i] ? <Icon name={icons[i]} size={14} /> : null}
          <span className={compact ? 'nui-t-smallStrong nui-one-line' : 'nui-t-strong nui-one-line'}>{label}</span>
        </button>
      ))}
    </div>
  )
}

function Chip({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const node = p.node
  const selected = p.bool('selected')
  const enabled = p.bool('enabled')
  const hue = hueColor(p.en('hue'))
  const toned = chipColor(p.en('tone'))
  const fg = hue ? (hueText(p.en('hue')) as string) : selected ? 'var(--nui-text)' : (toned ?? 'var(--nui-muted)')
  const edge = hue
    ? mix(hue, selected ? 60 : 35)
    : toned
      ? mix(toned, selected ? 60 : 35)
      : selected
        ? mix('var(--nui-text)', 30)
        : 'var(--nui-hairline)'
  const fill = !selected
    ? 'var(--nui-canvas)'
    : hue
      ? `color-mix(in srgb, ${hue} 14%, var(--nui-canvas))`
      : 'var(--nui-elevated)'
  const press = subscribed(p, 'press') ? () => fire(node, 'press') : null
  const long = subscribed(p, 'longPress') ? () => fire(node, 'longPress') : null
  const handlers = usePress(press, long, { enabled })
  const attrs = common(p, parent, 'nui-chip nui-natural', { color: fg, borderColor: edge, background: fill })
  const count = p.str('count')
  const icon = p.str('icon')
  const content = (
    <>
      {icon ? <Icon name={icon} size={14} /> : null}
      <span className="nui-t-smallStrong nui-one-line">{p.text('text')}</span>
      {count ? (
        <span className="nui-chip-count" data-selected={selected || undefined}>
          {count}
        </span>
      ) : null}
    </>
  )
  if (!press && !long) return <span {...attrs}>{content}</span>
  return (
    <button type="button" {...attrs} {...handlers} disabled={!enabled} aria-pressed={selected}>
      {content}
    </button>
  )
}

/** The box of a Checkbox: empty (a 1.5 px input edge), or filled in the ink with a check or a dash. */
export function CheckboxBox({ state }: { state: 'on' | 'off' | 'mixed' }): ReactNode {
  return (
    <span className="nui-checkbox-box" data-state={state} aria-hidden>
      {state === 'on' ? (
        <svg viewBox="0 0 18 18" width="18" height="18" role="presentation">
          <path
            d="M4.5 9.5l3 3 6-6.5"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      ) : state === 'mixed' ? (
        <svg viewBox="0 0 18 18" width="18" height="18" role="presentation">
          <path d="M5 9h8" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
        </svg>
      ) : null}
    </span>
  )
}

function Checkbox({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const scope = useContext(ItemContext)
  const node = p.node
  const checked = p.bool('checked')
  const mixed = p.bool('indeterminate')
  const enabled = p.bool('enabled')
  const label = p.str('text') || null
  const struck = checked && !mixed && p.bool('strike')
  const toggle = () => {
    if (!enabled) return
    const next = mixed || !checked
    if (!scope) {
      host.setLocal(node.id, 'indeterminate', false)
      host.setLocal(node.id, 'checked', next)
    }
    fire(node, 'change', [next])
  }
  const attrs = common(p, parent, 'nui-checkbox')
  return (
    // biome-ignore lint/a11y/useSemanticElements: the app's checkbox, a button carrying the checkbox role
    <button
      type="button"
      role="checkbox"
      aria-checked={mixed ? 'mixed' : checked}
      {...attrs}
      aria-label={attrs['aria-label'] ?? label ?? undefined}
      disabled={!enabled}
      onClick={(e) => {
        e.stopPropagation()
        toggle()
      }}
    >
      <CheckboxBox state={mixed ? 'mixed' : checked ? 'on' : 'off'} />
      {label !== null ? (
        <span className="nui-t-body nui-checkbox-label" data-struck={struck || undefined}>
          {label}
        </span>
      ) : null}
    </button>
  )
}

// ── TextField ────────────────────────────────────────────────────────────────

const INPUT_MODE: Record<string, 'text' | 'url' | 'search' | 'email' | 'decimal'> = {
  text: 'text',
  url: 'url',
  search: 'search',
  email: 'email',
  number: 'decimal',
  password: 'text',
}

const ENTER_HINT: Record<string, 'go' | 'search' | 'send' | 'done' | 'next' | undefined> = {
  default: undefined,
  go: 'go',
  search: 'search',
  send: 'send',
  done: 'done',
  next: 'next',
}

/** The focus of a field: what `iii.ui.focus` asks for, and `autofocus`. */
export function useFieldFocus(
  id: number,
  autofocus: boolean,
  ref: RefObject<HTMLInputElement | HTMLTextAreaElement | null>,
): void {
  const host = useHost()
  const top = useContext(TopCardContext)

  // ui.focus: each request once, then forgotten; only on the top card.
  useEffect(() => {
    const apply = () => {
      const want = host.focusRequests.get(id)
      if (want === undefined) return
      host.focusRequests.delete(id)
      const el = ref.current
      if (!el || !top) return
      if (want) el.focus()
      else el.blur()
    }
    apply()
    return host.subscribeNode(id, apply)
  }, [host, id, top, ref])

  // autofocus: once, when it first shows on the top card.
  const autofocused = useRef(false)
  useEffect(() => {
    if (!autofocus || autofocused.current || !top) return
    autofocused.current = true
    ref.current?.focus({ preventScroll: true })
  }, [autofocus, top, ref])
}

function TextField({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const node = p.node
  const id = node.id
  const ref = useRef<HTMLInputElement & HTMLTextAreaElement>(null)
  const text = node.text ?? ''
  const keyboard = p.en('keyboard') ?? 'text'
  const lines = Math.min(40, Math.max(1, p.num('lines') ?? 1))
  const single = lines === 1
  const enabled = p.bool('enabled')
  const label = p.str('label')
  const error = p.str('error')
  const hint = p.str('hint')
  const leading = p.str('leadingIcon')
  const clearable = p.bool('clearable')
  const selectAll = p.bool('selectAllOnFocus')
  const noCorrect = keyboard === 'url' || keyboard === 'email' || keyboard === 'password'
  const correct = p.bool('autocorrect') && !noCorrect
  let action = p.en('imeAction') ?? 'default'
  // One line with no action of its own: Enter submits (Done), as the keyboard's key says.
  if (action === 'default' && single && keyboard !== 'search') action = 'done'

  useFieldFocus(id, p.bool('autofocus'), ref)

  // A multi-line field grows with its text, from `lines` lines to eight, and scrolls from there on, as in the apps.
  useLayoutEffect(() => {
    const el = ref.current
    if (single || !el) return
    el.style.height = 'auto'
    const most = (Number.parseFloat(getComputedStyle(el).lineHeight) || 20) * Math.max(lines, 8)
    el.style.height = `${Math.min(el.scrollHeight, most)}px`
  })

  const submit = () => host.emit(id, 'submit', [node.text ?? ''])
  const onChange = (e: ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => host.textEdited(id, e.target.value)
  const onKeyDown = (e: KeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
    if (e.key !== 'Enter' || e.nativeEvent.isComposing) return
    if (!single && (e.shiftKey || action === 'default')) return
    e.preventDefault()
    submit()
    if (action === 'done') e.currentTarget.blur()
    else if (action === 'next') {
      const card = e.currentTarget.closest('.nui-card-page') ?? document
      const fields = [...card.querySelectorAll<HTMLElement>('.nui-field-input:not(:disabled)')]
      fields[fields.indexOf(e.currentTarget) + 1]?.focus()
    }
  }
  const shared = {
    ref,
    className: p.bool('mono') ? 'nui-field-input nui-field-mono' : 'nui-field-input',
    value: text,
    placeholder: p.str('placeholder') ?? undefined,
    disabled: !enabled,
    spellCheck: correct,
    autoCorrect: correct ? 'on' : 'off',
    autoCapitalize: noCorrect ? 'off' : undefined,
    enterKeyHint: ENTER_HINT[action],
    'aria-invalid': error !== null || undefined,
    onChange,
    onKeyDown,
    onCompositionStart: () => host.setComposing(id, true),
    onCompositionEnd: (e: { currentTarget: { value: string } }) => {
      host.setComposing(id, false)
      if (e.currentTarget.value !== (node.text ?? '')) host.textEdited(id, e.currentTarget.value)
    },
    onFocus: (e: { currentTarget: HTMLInputElement | HTMLTextAreaElement }) => {
      host.emit(id, 'focus', [true])
      if (selectAll) {
        const el = e.currentTarget
        requestAnimationFrame(() => el.select())
      }
    },
    onBlur: () => host.emit(id, 'focus', [false]),
  }
  const attrs = common(p, parent, 'nui-field', undefined, { padding: 'outside' })
  const inputLabel = attrs['aria-label'] ?? label ?? p.str('placeholder') ?? undefined
  return (
    <div {...attrs} aria-label={undefined} data-disabled={!enabled || undefined}>
      {label !== null ? <span className="nui-t-smallStrong nui-field-label">{label}</span> : null}
      <div className="nui-field-box" data-error={error !== null || undefined} data-multiline={!single || undefined}>
        {leading ? <Icon name={leading} size={16} color="var(--nui-muted)" /> : null}
        {single ? (
          <input
            {...shared}
            type={keyboard === 'password' ? 'password' : keyboard === 'search' ? 'search' : 'text'}
            inputMode={INPUT_MODE[keyboard]}
            aria-label={inputLabel}
          />
        ) : (
          <textarea {...shared} rows={lines} aria-label={inputLabel} />
        )}
        {clearable && text && enabled ? (
          <button
            type="button"
            className="nui-field-clear"
            aria-label="Clear"
            onClick={(e) => {
              e.stopPropagation()
              host.textEdited(id, '')
              ref.current?.focus()
            }}
          >
            <Icon name="x" size={16} />
          </button>
        ) : null}
      </div>
      {error !== null || hint !== null ? (
        <span className="nui-t-small nui-field-note" data-error={error !== null || undefined}>
          {error ?? hint}
        </span>
      ) : null}
    </div>
  )
}

export const INPUTS_COMPONENTS: Record<string, NodeComponent> = {
  Button,
  IconButton,
  TextField,
  Switch,
  Segmented,
  Chip,
  Checkbox,
}
