/**
 * What floats over the host's cards: the toast (with its action), and the dialogs of `ui.actionMenu`,
 * `ui.confirm`, `ui.prompt` and `openUrl`'s "Open this link?", one at a time, in the app's look.
 */

import { type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { Dialog, Toast, WebHost } from '../host/host'
import { Icon } from './core'
import { useHostState } from './view-state'

export function Overlays({ host, pointer }: { host: WebHost; pointer: Pointer }): ReactNode {
  const state = useHostState(host)
  return (
    <>
      {state.dialog ? <DialogView key={state.dialog.id} host={host} dialog={state.dialog} pointer={pointer} /> : null}
      {state.toast ? <ToastView key={state.toast.id} host={host} toast={state.toast} /> : null}
    </>
  )
}

const TOAST_ICON: Record<Toast['kind'], { icon: string; color: string }> = {
  info: { icon: 'info', color: 'var(--nui-muted)' },
  success: { icon: 'circle-check', color: 'var(--nui-success-text)' },
  error: { icon: 'circle-alert', color: 'var(--nui-destructive-text)' },
}

function ToastView({ host, toast }: { host: WebHost; toast: Toast }): ReactNode {
  const look = TOAST_ICON[toast.kind] ?? TOAST_ICON.info
  return (
    <div className="nui-toast-layer">
      <div className="nui-toast" role={toast.kind === 'error' ? 'alert' : 'status'} data-kind={toast.kind}>
        <Icon name={look.icon} size={16} color={look.color} />
        <span className="nui-t-body nui-toast-text">{toast.text}</span>
        {toast.action ? (
          <button
            type="button"
            className="nui-toast-action nui-t-smallStrong"
            onClick={() => host.toastDone(toast.id, true)}
          >
            {toast.action}
          </button>
        ) : null}
        <button
          type="button"
          className="nui-toast-close"
          aria-label="Dismiss"
          onClick={() => host.toastDone(toast.id, false)}
        >
          <Icon name="x" size={14} />
        </button>
      </div>
    </div>
  )
}

/** Escape answers `cancel`; the focus starts on `first`. */
function useDialogKeys(cancel: () => void, first: RefObject<HTMLElement | null>): void {
  const cb = useRef(cancel)
  cb.current = cancel
  useEffect(() => {
    first.current?.focus({ preventScroll: true })
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      cb.current()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [first])
}

function DialogView({ host, dialog, pointer }: { host: WebHost; dialog: Dialog; pointer: Pointer }): ReactNode {
  switch (dialog.kind) {
    case 'menu':
      return <MenuView host={host} dialog={dialog} pointer={pointer} />
    case 'confirm':
      return (
        <AlertView
          host={host}
          id={dialog.id}
          title={dialog.title}
          message={dialog.message}
          confirm={dialog.confirm}
          destructive={dialog.destructive}
          cancelValue={false}
          confirmValue={true}
        />
      )
    case 'prompt':
      return <PromptView host={host} dialog={dialog} />
    case 'openUrl':
      return (
        <AlertView
          host={host}
          id={dialog.id}
          title="Open this link?"
          message={dialog.url}
          mono
          confirm="Open"
          cancelValue={false}
          confirmValue={true}
        />
      )
  }
}

function AlertView({
  host,
  id,
  title,
  message,
  mono,
  confirm,
  destructive,
  cancelValue,
  confirmValue,
}: {
  host: WebHost
  id: number
  title: string
  message?: string
  mono?: boolean
  confirm: string
  destructive?: boolean
  cancelValue: boolean | null
  confirmValue: boolean
}): ReactNode {
  const ok = useRef<HTMLButtonElement>(null)
  const cancel = () => host.answerDialog(id, cancelValue)
  useDialogKeys(cancel, ok)
  return (
    <div className="nui-dialog-layer">
      <div className="nui-scrim" onClick={cancel} aria-hidden />
      <div className="nui-dialog" role="alertdialog" aria-modal="true" aria-label={title}>
        <h2 className="nui-t-heading nui-dialog-title">{title}</h2>
        {message ? (
          <p className={mono ? 'nui-t-id nui-dialog-message nui-break' : 'nui-t-body nui-dialog-message'}>{message}</p>
        ) : null}
        <div className="nui-dialog-buttons">
          <button type="button" className="nui-button" data-kind="secondary" onClick={cancel}>
            <span className="nui-t-strong">Cancel</span>
          </button>
          <button
            ref={ok}
            type="button"
            className="nui-button"
            data-kind={destructive ? 'destructive' : 'primary'}
            onClick={() => host.answerDialog(id, confirmValue)}
          >
            <span className="nui-t-strong">{confirm}</span>
          </button>
        </div>
      </div>
    </div>
  )
}

function PromptView({ host, dialog }: { host: WebHost; dialog: Extract<Dialog, { kind: 'prompt' }> }): ReactNode {
  const [text, setText] = useState(dialog.initial ?? '')
  const input = useRef<HTMLInputElement>(null)
  const cancel = () => host.answerDialog(dialog.id, null)
  useDialogKeys(cancel, input)
  useEffect(() => {
    input.current?.select()
  }, [])
  const keyboard = dialog.keyboard ?? 'text'
  return (
    <div className="nui-dialog-layer">
      <div className="nui-scrim" onClick={cancel} aria-hidden />
      <form
        className="nui-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={dialog.title}
        onSubmit={(e) => {
          e.preventDefault()
          host.answerDialog(dialog.id, text)
        }}
      >
        <h2 className="nui-t-heading nui-dialog-title">{dialog.title}</h2>
        {dialog.message ? <p className="nui-t-body nui-dialog-message">{dialog.message}</p> : null}
        <div className="nui-field-box">
          <input
            ref={input}
            className={dialog.mono ? 'nui-field-input nui-field-mono' : 'nui-field-input'}
            value={text}
            placeholder={dialog.placeholder}
            type={keyboard === 'password' ? 'password' : 'text'}
            inputMode={keyboard === 'number' ? 'decimal' : keyboard === 'password' ? 'text' : (keyboard as 'text')}
            aria-label={dialog.title}
            onChange={(e) => setText(e.target.value)}
          />
        </div>
        <div className="nui-dialog-buttons">
          <button type="button" className="nui-button" data-kind="secondary" onClick={cancel}>
            <span className="nui-t-strong">Cancel</span>
          </button>
          <button type="submit" className="nui-button" data-kind="primary">
            <span className="nui-t-strong">{dialog.confirm}</span>
          </button>
        </div>
      </form>
    </div>
  )
}

/** Where the mouse is over the host, in the window; null: it isn't, or what pressed last was a finger. */
export type Pointer = RefObject<{ x: number; y: number } | null>

/**
 * Where a menu goes: under its node (over it near the bottom), its end on the node's end; without a node, from the
 * mouse down (or up near the bottom). Null: neither is there, and it is a sheet.
 */
function usePlace(anchor: number | null, pointer: Pointer, menu: RefObject<HTMLElement | null>) {
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null)
  useLayoutEffect(() => {
    const el = menu.current
    const layer = el?.parentElement
    if (!el || !layer) return
    const target = anchor === null ? null : layer.closest('.nui-host')?.querySelector(`[data-nui-id="${anchor}"]`)
    const box = layer.getBoundingClientRect()
    const w = el.offsetWidth
    const h = el.offsetHeight
    const at = target?.getBoundingClientRect()
    const mouse = pointer.current
    if (!at && !mouse) return
    const [above, below, start] = at
      ? [at.top - 4, at.bottom + 4, at.right - w]
      : [mouse?.y ?? 0, mouse?.y ?? 0, mouse?.x ?? 0]
    const top = below - box.top + h > box.height - 8 ? Math.max(8, above - box.top - h) : below - box.top
    setPos({ top, left: Math.min(Math.max(8, start - box.left), Math.max(8, box.width - w - 8)) })
  }, [anchor, pointer, menu])
  return pos
}

function MenuView({
  host,
  dialog,
  pointer,
}: {
  host: WebHost
  dialog: Extract<Dialog, { kind: 'menu' }>
  pointer: Pointer
}): ReactNode {
  const menu = useRef<HTMLDivElement>(null)
  const first = useRef<HTMLButtonElement>(null)
  const cancel = () => host.answerDialog(dialog.id, -1)
  useDialogKeys(cancel, first)
  const pos = usePlace(dialog.anchor, pointer, menu)
  return (
    <div className="nui-dialog-layer" data-menu={pos ? 'anchored' : 'sheet'}>
      <div
        className="nui-scrim"
        data-clear={dialog.anchor !== null || pos !== null || undefined}
        onClick={cancel}
        aria-hidden
      />
      <div
        ref={menu}
        className="nui-menu"
        role="menu"
        aria-label={dialog.title ?? 'Actions'}
        style={pos ? { position: 'absolute', top: pos.top, left: pos.left } : undefined}
        onKeyDown={(e) => {
          if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
          e.preventDefault()
          const items = [...e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')]
          const i = items.indexOf(document.activeElement as HTMLButtonElement)
          items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus()
        }}
      >
        {dialog.title || dialog.subtitle ? (
          <div className="nui-menu-header">
            {dialog.title ? <div className="nui-t-smallStrong nui-menu-title">{dialog.title}</div> : null}
            {dialog.subtitle ? <div className="nui-t-small nui-faint">{dialog.subtitle}</div> : null}
          </div>
        ) : null}
        {dialog.actions.map((a, i) => (
          <button
            // biome-ignore lint/suspicious/noArrayIndexKey: the actions are positional (the answer is the index)
            key={i}
            ref={i === 0 ? first : undefined}
            type="button"
            role="menuitem"
            className="nui-menu-item"
            data-divider={(i > 0 && a.divider) || undefined}
            data-destructive={a.destructive || undefined}
            onClick={() => host.answerDialog(dialog.id, i)}
          >
            {a.icon ? <Icon name={a.icon} size={16} /> : <span className="nui-menu-icon-gap" />}
            <span className="nui-t-body nui-menu-label">{a.label}</span>
            {a.hint ? <span className="nui-t-small nui-faint">{a.hint}</span> : null}
            {a.checked ? <Icon name="check" size={16} color="var(--nui-text)" /> : null}
          </button>
        ))}
      </div>
    </div>
  )
}
