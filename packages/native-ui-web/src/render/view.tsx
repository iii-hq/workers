/**
 * A host's whole UI: the deck of page cards (the top one shown, the others
 * kept mounted underneath so they keep their scroll), or a widget in its
 * cell while the deck is empty, the failure screen, the toast and the
 * dialogs, inside a `.nui-root` that carries the theme.
 */

import { type MouseEvent, type PointerEvent, type ReactNode, useCallback, useRef, useState } from 'react'
import type { Card, MountedWidget, WebHost } from '../host/host'
import { ALL_COMPONENTS } from './components'
import {
  CardElementContext,
  HostContext,
  Icon,
  OverlayContext,
  type PageFrame,
  PageFrameContext,
  ParentContext,
  TopCardContext,
  WideContext,
  type WidgetFrame,
  WidgetFrameContext,
} from './core'
import { NodeView, register } from './node'
import { Overlays } from './overlays'
import { useHostState } from './view-state'

export interface HostViewProps {
  host: WebHost
  className?: string
}

export { useHostState }

register(ALL_COMPONENTS)

/** A press on something of the page leaves a MessageField its focus and what is selected in it (field.focus). */
function keepField(e: MouseEvent): void {
  const pressed = e.target as HTMLElement
  if (!document.activeElement?.matches('.nui-msg-area') || pressed.closest('input, textarea, select')) return
  if (pressed.closest('button, a, [role="button"]')) e.preventDefault()
}

/** The host's UI; size it from outside (it fills its box). */
export function HostView({ host, className }: HostViewProps): ReactNode {
  const state = useHostState(host)
  const [frame, setFrame] = useState<HTMLDivElement | null>(null)
  const ref = useCallback((el: HTMLDivElement | null) => setFrame(el), [])
  const wide = state.env.windowClass === 'wide'
  // A menu without an anchor opens where the mouse is.
  const pointer = useRef<{ x: number; y: number } | null>(null)
  const pointed = (e: PointerEvent) => {
    pointer.current = e.pointerType === 'mouse' ? { x: e.clientX, y: e.clientY } : null
  }
  const gone = () => {
    pointer.current = null
  }
  return (
    <HostContext.Provider value={host}>
      <WideContext.Provider value={wide}>
        <OverlayContext.Provider value={frame}>
          {/* biome-ignore lint/a11y/noStaticElementInteractions: nothing is pressed here, only a focus kept. */}
          <div
            ref={ref}
            className={className ? `nui-root nui-host ${className}` : 'nui-root nui-host'}
            data-theme={state.env.theme}
            data-window={state.env.windowClass}
            onMouseDown={keepField}
            onPointerDownCapture={pointed}
            onPointerMove={pointed}
            onPointerLeave={gone}
          >
            {state.status === 'failed' ? (
              <Failure host={host} kind={state.failure?.kind ?? ''} message={state.failure?.message ?? ''} />
            ) : state.status === 'loading' ? (
              <div className="nui-loading">
                <span className="nui-spinner" style={{ width: 20, height: 20 }} />
              </div>
            ) : state.widget && !state.deck.length ? (
              <WidgetCell
                key={state.generation}
                host={host}
                widget={state.widget}
                root={state.roots.get(state.widget.inst)}
              />
            ) : (
              <div className="nui-deck" key={state.generation}>
                {state.deck.map((card, i) => (
                  <CardView
                    key={card.inst}
                    host={host}
                    card={card}
                    top={i === state.deck.length - 1}
                    root={state.roots.get(card.inst)}
                  />
                ))}
              </div>
            )}
            <Overlays host={host} pointer={pointer} />
          </div>
        </OverlayContext.Provider>
      </WideContext.Provider>
    </HostContext.Provider>
  )
}

function CardView({
  host,
  card,
  top,
  root,
}: {
  host: WebHost
  card: Card
  top: boolean
  root: number | undefined
}): ReactNode {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const frame: PageFrame = {
    inst: card.inst,
    onBack: card.pushed ? () => host.back() : null,
    modal: card.modal,
    place: true,
  }
  return (
    <section
      ref={setEl}
      inert={!top || undefined}
      className="nui-card-page"
      data-top={top || undefined}
      data-modal={card.modal || undefined}
      aria-hidden={!top || undefined}
      data-page={card.name}
    >
      {root === undefined ? (
        <div className="nui-loading">
          <span className="nui-spinner" style={{ width: 20, height: 20 }} />
        </div>
      ) : (
        <TopCardContext.Provider value={top}>
          <CardElementContext.Provider value={el}>
            <PageFrameContext.Provider value={frame}>
              <ParentContext.Provider value="column">
                <NodeView id={root} />
              </ParentContext.Provider>
            </PageFrameContext.Provider>
          </CardElementContext.Provider>
        </TopCardContext.Provider>
      )}
    </section>
  )
}

/** A widget in its cell: the box the Home grid gives it, and a tap that opens its page. */
function WidgetCell({
  host,
  widget,
  root,
}: {
  host: WebHost
  widget: MountedWidget
  root: number | undefined
}): ReactNode {
  const frame: WidgetFrame = {
    title: widget.declaration.title,
    icon: widget.declaration.icon,
    size: widget.size,
    onOpen: (page, params) => host.openFromWidget(page, params),
  }
  return (
    <div
      className="nui-widget-cell"
      style={{ width: widget.w, height: widget.h }}
      data-widget={widget.declaration.id}
      data-size={widget.size}
    >
      {root === undefined ? (
        <div className="nui-loading">
          <span className="nui-spinner" style={{ width: 20, height: 20 }} />
        </div>
      ) : (
        <WidgetFrameContext.Provider value={frame}>
          <ParentContext.Provider value="column">
            <NodeView id={root} />
          </ParentContext.Provider>
        </WidgetFrameContext.Provider>
      )}
    </div>
  )
}

/** The app's failure screen: what stopped, and Restart. */
function Failure({ host, kind, message }: { host: WebHost; kind: string; message: string }): ReactNode {
  const title =
    kind === 'catalog'
      ? 'Needs a newer iii app'
      : kind === 'watchdog'
        ? 'The app stopped responding'
        : 'The app stopped'
  return (
    <div className="nui-failure" role="alert">
      <div className="nui-empty-icon">
        <Icon name="circle-alert" size={22} color="var(--nui-destructive-text)" />
      </div>
      <div className="nui-t-title" style={{ color: 'var(--nui-text)' }}>
        {title}
      </div>
      <div className="nui-t-small nui-failure-detail">{message}</div>
      <button type="button" className="nui-button" data-kind="secondary" onClick={() => host.restart()}>
        <Icon name="rotate-ccw" size={16} />
        <span className="nui-t-strong">Restart</span>
      </button>
    </div>
  )
}
