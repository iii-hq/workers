/**
 * `<NativeUiStill>`: a tree in named form (the test harness's `tree()`, a conformance file's `tree`) drawn with
 * the same components as a running app, with no VM: a host that never starts holds the tree, and the still is
 * inert (no focus, no taps, nothing sent). The docs site's catalogue draws its thumbnails with it.
 */

import { type CSSProperties, type ReactNode, useMemo, useState } from 'react'
import { type CallHandler, WebHost } from '../host/host'
import type { NodeView as NamedNode } from '../host/tree'
import { ALL_COMPONENTS } from './components'
import {
  CardElementContext,
  HostContext,
  OverlayContext,
  type PageFrame,
  PageFrameContext,
  ParentContext,
  TopCardContext,
  WideContext,
} from './core'
import { NodeView, register } from './node'

register(ALL_COMPONENTS)

export interface NativeUiStillProps {
  /** The tree in named form: type and prop names, enum values by name, slots by name. */
  tree: NamedNode
  /**
   * `page`: the tree is a page's root (a `Page`, a `ListDetail`), drawn as a card of the app fills its window;
   * `inline` (the default): a piece laid out in a column, at its natural size.
   */
  place?: 'page' | 'inline'
  /** Default `compact`. */
  windowClass?: 'compact' | 'wide'
  /** Default: the page's (`data-theme` on an ancestor). */
  theme?: 'dark' | 'light'
  /** Who answers for the tree's files (a Canvas's pictures): functions of `ns`, the namespace it was made with. */
  calls?: Record<string, CallHandler>
  ns?: string
  /** The tree's HTML pages are the caller's own (WebHostOptions.ownPages). */
  ownPages?: boolean
  className?: string
  style?: CSSProperties
}

const FRAME: PageFrame = { inst: 1, onBack: null, modal: false, place: true }

export function NativeUiStill({
  tree,
  place = 'inline',
  windowClass = 'compact',
  theme,
  calls,
  ns = 'still',
  ownPages,
  className,
  style,
}: NativeUiStillProps): ReactNode {
  const still = useMemo(() => {
    const host = new WebHost({ bundle: '', ns, calls, ownPages, env: { windowClass, ...(theme ? { theme } : {}) } })
    const root = host.tree.load(tree)
    if (root !== null) host.tree.roots.set(FRAME.inst, root)
    return { host, root }
  }, [tree, windowClass, theme, calls, ns, ownPages])
  const [frame, setFrame] = useState<HTMLDivElement | null>(null)
  const [card, setCard] = useState<HTMLElement | null>(null)
  const classes = ['nui-root', 'nui-still', className].filter(Boolean).join(' ')
  const node = still.root === null ? null : <NodeView id={still.root} />
  return (
    <HostContext.Provider value={still.host}>
      <WideContext.Provider value={windowClass === 'wide'}>
        <OverlayContext.Provider value={frame}>
          <div
            ref={setFrame}
            className={classes}
            data-theme={theme}
            data-window={windowClass}
            data-place={place}
            inert
            aria-hidden
            style={style}
          >
            <TopCardContext.Provider value={true}>
              <PageFrameContext.Provider value={place === 'page' ? FRAME : null}>
                {place === 'page' ? (
                  <section ref={setCard} className="nui-card-page" data-top>
                    <CardElementContext.Provider value={card}>
                      <ParentContext.Provider value="column">{node}</ParentContext.Provider>
                    </CardElementContext.Provider>
                  </section>
                ) : (
                  <ParentContext.Provider value="column">{node}</ParentContext.Provider>
                )}
              </PageFrameContext.Provider>
            </TopCardContext.Provider>
          </div>
        </OverlayContext.Provider>
      </WideContext.Provider>
    </HostContext.Provider>
  )
}
