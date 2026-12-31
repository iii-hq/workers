/**
 * Page chrome (design §6.6): Page, ListDetail, Sheet, RemoteScreen (a static frame here: the web host
 * streams no remote browser), and Widget (catalogue 4): a widget's frame, header and tap.
 */

import { type ReactNode, useContext, useEffect } from 'react'
import { createPortal } from 'react-dom'
import {
  CardElementContext,
  common,
  Icon,
  InVerticalScrollContext,
  InWidgetContext,
  ItemContext,
  mix,
  OverlayContext,
  type PageFrame,
  PageFrameContext,
  ParentContext,
  subscribed,
  TopCardContext,
  toneColor,
  useFire,
  useHost,
  usePress,
  WideContext,
  WidgetFrameContext,
} from './core'
import { Children, type NodeComponent, type NodeProps, NodeView } from './node'

// ── Page ─────────────────────────────────────────────────────────────────────

/** The card's top bar: the chevron (an `X` on a modal page), the leading slot, title and subtitle, the actions. */
function TopBar({
  title,
  subtitle,
  subtitleMono,
  onBack,
  modal,
  leading,
  actions,
  onPress,
}: {
  title: string
  subtitle: string | null
  subtitleMono: boolean
  onBack: (() => void) | null
  modal: boolean
  leading: ReactNode
  actions: ReactNode
  /** The title and the subtitle are a button. */
  onPress: (() => void) | null
}): ReactNode {
  const titles = (
    <>
      <h2 className="nui-t-heading nui-one-line nui-top-title">{title}</h2>
      {subtitle !== null ? (
        <span className={subtitleMono ? 'nui-t-idSmall nui-one-line nui-faint' : 'nui-t-small nui-one-line nui-faint'}>
          {subtitle}
        </span>
      ) : null}
    </>
  )
  return (
    <header className="nui-top-bar" data-back={onBack ? true : undefined}>
      {onBack ? (
        <button
          type="button"
          className="nui-icon-button nui-top-back"
          aria-label={modal ? 'Close' : 'Back'}
          title={modal ? 'Close' : 'Back'}
          onClick={(e) => {
            e.stopPropagation()
            onBack()
          }}
        >
          <Icon name={modal ? 'x' : 'chevron-left'} size={18} color="var(--nui-text)" />
        </button>
      ) : null}
      {leading ? <div className="nui-top-leading">{leading}</div> : null}
      <div className="nui-top-titles">
        {onPress ? (
          <button type="button" className="nui-top-press" onClick={onPress}>
            {titles}
          </button>
        ) : (
          titles
        )}
      </div>
      {actions ? <div className="nui-top-actions">{actions}</div> : null}
    </header>
  )
}

function Page({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const frame = useContext(PageFrameContext)
  const scope = useContext(ItemContext)
  const node = p.node
  // A Page is a page only as a card's root or a ListDetail's detail; elsewhere it draws its body.
  if (!frame?.place || scope) {
    return (
      <div {...common(p, parent, 'nui-column nui-stretch')}>
        <Children node={node} slot={0} parent="column" />
      </div>
    )
  }
  const inner: PageFrame = { ...frame, place: false }
  const has = (slot: number) => (node.slots.get(slot)?.length ?? 0) > 0
  const attrs = common(p, parent, 'nui-page', { height: '100%' })
  return (
    <PageFrameContext.Provider value={inner}>
      <div {...attrs}>
        {p.bool('topBar') ? (
          <TopBar
            title={p.text('title')}
            subtitle={p.str('subtitle')}
            subtitleMono={p.bool('subtitleMono')}
            onBack={frame.onBack}
            modal={frame.modal}
            leading={has(4) ? <Children node={node} slot={4} parent="row" /> : null}
            actions={has(1) ? <Children node={node} slot={1} parent="row" /> : null}
            onPress={subscribed(p, 'press') ? () => fire(node, 'press') : null}
          />
        ) : null}
        {has(2) ? (
          <div className="nui-page-top nui-stretch">
            <Children node={node} slot={2} parent="column" />
          </div>
        ) : null}
        <div className="nui-page-body nui-stretch">
          <Children node={node} slot={0} parent="column" />
        </div>
        {has(3) ? (
          <div className="nui-page-bottom nui-stretch">
            <Children node={node} slot={3} parent="column" />
          </div>
        ) : null}
      </div>
    </PageFrameContext.Provider>
  )
}

// ── ListDetail ───────────────────────────────────────────────────────────────

function ListDetail({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const wide = useContext(WideContext)
  const frame = useContext(PageFrameContext)
  const card = useContext(CardElementContext)
  const scope = useContext(ItemContext)
  const node = p.node
  const showDetail = p.bool('showDetail')
  const detail = showDetail ? node.slots.get(2)?.[0] : undefined
  const fill = p.bool('listFill') && !showDetail
  const inst = frame?.inst ?? 0
  const detailIsPage = detail !== undefined && host.typeName(host.tree.nodes.get(detail)?.type ?? -1) === 'Page'
  const dismiss = () => {
    if (!scope) host.setLocal(node.id, 'showDetail', false)
    host.emit(node.id, 'dismiss')
  }
  const attrs = common(p, parent, wide ? 'nui-list-detail' : 'nui-list-detail nui-stretch', undefined)
  const list = <Children node={node} slot={1} parent="column" />

  if (!wide) {
    // Compact: the list; an open detail covers the card, its chevron closes it (the script hears dismiss).
    return (
      <div {...attrs} data-mode="compact">
        {list}
        {detail !== undefined && card
          ? createPortal(
              <section className="nui-detail-card">
                <PageFrameContext.Provider value={{ inst, onBack: dismiss, modal: false, place: detailIsPage }}>
                  <ParentContext.Provider value="column">
                    <NodeView id={detail} />
                  </ParentContext.Provider>
                </PageFrameContext.Provider>
              </section>,
              card,
            )
          : null}
      </div>
    )
  }

  // Wide: the list (360 px or its listWidth, or the whole width with listFill and no detail) | a hairline | the detail.
  const own = p.num('listWidth')
  const width = own === null || fill ? undefined : Math.min(480, Math.max(200, own))
  const closable = detail !== undefined && p.bool('listFill') && subscribed(p, 'dismiss') && !scope
  return (
    <div {...attrs} data-mode="wide" data-fill={fill || undefined}>
      <div className="nui-list-detail-list nui-stretch" style={width ? { width, flexBasis: width } : undefined}>
        {list}
      </div>
      {fill ? null : (
        <div className="nui-list-detail-detail nui-stretch">
          {detail !== undefined ? (
            <PageFrameContext.Provider
              value={{ inst, onBack: closable ? dismiss : null, modal: closable, place: detailIsPage }}
            >
              <ParentContext.Provider value="column">
                <NodeView id={detail} />
              </ParentContext.Provider>
            </PageFrameContext.Provider>
          ) : (
            <div className="nui-list-detail-empty">
              <Children node={node} slot={3} parent="column" />
            </div>
          )}
        </div>
      )}
    </div>
  )
}

// ── Sheet ────────────────────────────────────────────────────────────────────

function Sheet({ p }: NodeProps): ReactNode {
  const host = useHost()
  const overlay = useContext(OverlayContext)
  const top = useContext(TopCardContext)
  const node = p.node
  const open = p.bool('open')
  const title = p.str('title')
  const shown = open && top && overlay !== null
  const close = () => {
    host.setLocal(node.id, 'open', false)
    host.emit(node.id, 'dismiss')
  }
  useEffect(() => {
    if (!shown) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.preventDefault()
      host.setLocal(node.id, 'open', false)
      host.emit(node.id, 'dismiss')
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [shown, host, node.id])
  if (!shown || !overlay) return null
  const attrs = common(p, 'none', 'nui-sheet-content nui-stretch', { gap: 12 })
  return createPortal(
    <div className="nui-sheet-layer">
      <div className="nui-scrim" onClick={close} aria-hidden />
      <div className="nui-sheet" role="dialog" aria-modal="true" aria-label={title ?? 'Sheet'}>
        <span className="nui-sheet-handle" aria-hidden />
        {title !== null ? <h2 className="nui-t-heading nui-sheet-title">{title}</h2> : null}
        <div {...attrs}>
          <InVerticalScrollContext.Provider value={true}>
            <Children node={node} slot={0} parent="scrollV" />
          </InVerticalScrollContext.Provider>
        </div>
      </div>
    </div>,
    overlay,
  )
}

// ── RemoteScreen ─────────────────────────────────────────────────────────────

/** A remote browser's screen: the app streams it from the engine; the web preview draws a frame saying so. */
function RemoteScreen({ p, parent }: NodeProps): ReactNode {
  const session = p.str('session')
  const placeholder = p.str('placeholder')
  const mobile = p.bool('mobile')
  const attrs = common(p, parent, 'nui-remote', { aspectRatio: mobile ? '9 / 16' : '16 / 10' })
  return (
    <div {...attrs} role="img" aria-label={attrs['aria-label'] ?? 'Remote screen'}>
      <div className="nui-empty-icon">
        <Icon name={mobile ? 'app-window' : 'monitor'} size={22} color="var(--nui-muted)" />
      </div>
      <div className="nui-t-strong" style={{ color: 'var(--nui-text)' }}>
        Remote screen
      </div>
      <div className="nui-t-small nui-remote-note">
        {placeholder ??
          'In the iii app this streams a remote browser session from the engine, and taps and keys go back to it. The web preview does not stream it.'}
      </div>
      {session ? <div className="nui-t-idSmall nui-faint nui-one-line">{session}</div> : null}
    </div>
  )
}

// ── Widget ───────────────────────────────────────────────────────────────────

/** A tone that tints the frame, not only the badge. */
const FRAME_TONES = new Set(['attention', 'danger'])

/**
 * A widget's root (catalogue 4): the frame, the header (the declaration's icon, the title, the subtitle, the
 * badge in its tone) and the body, which fills the rest of the cell and never scrolls. A tap opens the `open`
 * page (null: root). Outside a cell (a page, a still) it draws the same frame at its content's height.
 */
function Widget({ p, parent }: NodeProps): ReactNode {
  const frame = useContext(WidgetFrameContext)
  const node = p.node
  const tone = p.en('tone') ?? 'default'
  const title = p.str('title') ?? frame?.title ?? ''
  const subtitle = p.str('subtitle')
  const badge = p.str('badge')
  const open = p.str('open') ?? 'root'
  const given = p.raw('openParams')
  const params = given && typeof given === 'object' && !Array.isArray(given) ? given : {}
  const onOpen = frame?.onOpen
  const handlers = usePress(onOpen ? () => onOpen(open, params) : null, null, {
    role: onOpen ? 'button' : undefined,
  })
  const tint = FRAME_TONES.has(tone) ? toneColor(tone) : null
  const style = tint
    ? { borderColor: mix(tint, 55), background: `color-mix(in srgb, ${tint} 5%, var(--nui-card))` }
    : {}
  const attrs = common(p, parent, onOpen ? 'nui-widget nui-pressable' : 'nui-widget', style)
  return (
    <div {...attrs} {...handlers} data-size={frame?.size} data-cell={frame ? true : undefined}>
      <header className="nui-widget-head">
        {frame?.icon ? <Icon name={frame.icon} size={16} color="var(--nui-muted)" /> : null}
        {/* The whole title and subtitle on hover, where a narrow cell cuts them. */}
        <div className="nui-widget-titles" title={subtitle ? `${title} · ${subtitle}` : title || undefined}>
          <span className="nui-t-strong nui-one-line">{title}</span>
          {subtitle !== null ? <span className="nui-t-small nui-one-line nui-faint">{subtitle}</span> : null}
        </div>
        {badge !== null ? (
          <span
            className="nui-t-smallStrong nui-widget-badge"
            style={{
              color: tone === 'default' ? 'var(--nui-text-secondary)' : toneColor(tone),
              background: mix(tone === 'default' ? 'var(--nui-text)' : toneColor(tone), 10),
            }}
          >
            {badge}
          </span>
        ) : null}
      </header>
      <div className="nui-widget-body">
        <InWidgetContext.Provider value={true}>
          <InVerticalScrollContext.Provider value={false}>
            <Children node={node} slot={0} parent="column" />
          </InVerticalScrollContext.Provider>
        </InWidgetContext.Provider>
      </div>
    </div>
  )
}

export const CHROME_COMPONENTS: Record<string, NodeComponent> = { Page, ListDetail, Sheet, RemoteScreen, Widget }
