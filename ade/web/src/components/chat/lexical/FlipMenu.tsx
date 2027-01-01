import { Loader2 } from '@iii-workers/icons'
import type { MenuOption } from '@lexical/react/LexicalTypeaheadMenuPlugin'
import { Fragment, type ReactNode, useLayoutEffect, useRef } from 'react'
import { cn } from '@/lib/utils'

/**
 * The list the composer's `/`, `@` and `#` typeaheads share, and where it
 * stands.
 *
 * Lexical positions its anchor div just below the caret and re-sets its
 * `style.top/left` on every scroll, resize and edit. Rather than fight that,
 * a `transform` on the anchor keeps its repositioning working while we decide
 * where the menu really goes: at the composer's width, above everything that
 * belongs to the input (the queue, the tray, the card), or below the card
 * where there is more room. It never leaves what is on screen: the keyboard
 * of a phone covers the page without resizing it, so the room is measured on
 * the visual viewport.
 */

interface FlipMenuProps<T extends MenuOption> {
  anchorEl: HTMLElement
  /** The composer card: the menu takes its width and left edge. */
  frameEl?: HTMLElement | null
  /** What the menu lists ("Skills"), above the rows. */
  title?: string
  /** Quiet text at the title's end (a count). */
  titleMeta?: ReactNode
  /** A line under the rows: "Searching files…", "No tickets match". */
  footer?: string
  /** The footer names work in progress. */
  busy?: boolean
  options: T[]
  selectedIndex: number | null
  selectOptionAndCleanUp: (option: T) => void
  setHighlightedIndex: (index: number) => void
  getOptionKey: (option: T) => string
  /** Inner row content (glyph + labels); the row shell is shared. */
  renderOption: (option: T) => ReactNode
  /**
   * Groups: a header row is drawn above each option whose section differs
   * from the previous one. Keyboard order stays the flat option order.
   */
  getOptionSection?: (option: T) => MenuSection | null
}

export interface MenuSection {
  key: string
  label: string
}

const GAP = 8
const SAFE = 8
/** Seven rows, and never the chat's header on a phone with its keyboard up. */
const MAX_HEIGHT = 352
const MAX_SHARE = 0.6

/** Top of the composer's whole stack: the layers that sit above the card
 * (the folder tray, the queued messages) belong to the input too, so the
 * menu hangs above them instead of covering them. */
function stackTop(frame: HTMLElement): number {
  const shell = frame.closest('.composer-shell')
  const before = shell?.previousElementSibling
  const top = before?.matches('[data-composer-queue]') ? before : shell
  return (top ?? frame).getBoundingClientRect().top
}

/** What the keyboard and the browser's bars leave of the page. */
function visibleRange(): { top: number; bottom: number } {
  const viewport = window.visualViewport
  const top = viewport?.offsetTop ?? 0
  return {
    top: top + SAFE,
    bottom: top + (viewport?.height ?? window.innerHeight) - SAFE,
  }
}

export function FlipMenu<T extends MenuOption>({
  anchorEl,
  frameEl,
  title,
  titleMeta,
  footer,
  busy = false,
  options,
  selectedIndex,
  selectOptionAndCleanUp,
  setHighlightedIndex,
  getOptionKey,
  renderOption,
  getOptionSection,
}: FlipMenuProps<T>) {
  const menuRef = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    const adjust = () => {
      const menu = menuRef.current
      if (!menu) return
      /* IMPORTANT: read the anchor's layout (offsetTop/offsetLeft), not its
 visual rect. The bounding rect reflects the transform we apply
 here, so using it would make the placement flip on every
 MutationObserver fire and lock the UI. */
      const anchorTop = anchorEl.offsetTop - window.scrollY
      const anchorLeft = anchorEl.offsetLeft - window.scrollX
      const screen = visibleRange()
      const frame = frameEl?.getBoundingClientRect() ?? {
        top: anchorTop,
        bottom: anchorTop + anchorEl.offsetHeight,
        left: anchorLeft,
        width: 300,
      }
      const top = frameEl ? stackTop(frameEl) : frame.top
      const above = top - GAP - screen.top
      const below = screen.bottom - frame.bottom - GAP
      const most = Math.min(
        MAX_HEIGHT,
        (screen.bottom - screen.top) * MAX_SHARE,
      )
      const over = above >= Math.min(below, most)
      const width = `${Math.round(frame.width)}px`
      const maxHeight = `${Math.round(Math.max(0, Math.min(most, over ? above : below)))}px`
      if (menu.style.width !== width) menu.style.width = width
      if (menu.style.maxHeight !== maxHeight) menu.style.maxHeight = maxHeight
      const at = over ? top - GAP - menu.offsetHeight : frame.bottom + GAP
      const next = `translate(${Math.round(frame.left - anchorLeft)}px, ${Math.round(at - anchorTop)}px)`
      /* Guard against the MutationObserver → setter → MutationObserver loop. */
      if (anchorEl.style.transform !== next) anchorEl.style.transform = next
    }
    adjust()
    const mo = new MutationObserver(adjust)
    mo.observe(anchorEl, { attributes: true, attributeFilter: ['style'] })
    const ro = new ResizeObserver(adjust)
    if (menuRef.current) ro.observe(menuRef.current)
    if (frameEl) ro.observe(frameEl)
    const viewport = window.visualViewport
    window.addEventListener('resize', adjust)
    viewport?.addEventListener('resize', adjust)
    viewport?.addEventListener('scroll', adjust)
    document.addEventListener('scroll', adjust, true)
    return () => {
      mo.disconnect()
      ro.disconnect()
      window.removeEventListener('resize', adjust)
      viewport?.removeEventListener('resize', adjust)
      viewport?.removeEventListener('scroll', adjust)
      document.removeEventListener('scroll', adjust, true)
      anchorEl.style.transform = ''
    }
  }, [anchorEl, frameEl])

  return (
    <div
      ref={menuRef}
      data-composer-menu=""
      className="flex flex-col overflow-hidden rounded-lg border border-edge bg-popover p-1 font-inter text-sm text-ink shadow-floating pointer-coarse:text-base"
    >
      {title ? (
        <div className={cn(headClass, 'shrink-0')}>
          <span className="min-w-0 flex-1 truncate">{title}</span>
          {titleMeta != null ? (
            <span className="shrink-0 font-mono text-xs tabular-nums">
              {titleMeta}
            </span>
          ) : null}
        </div>
      ) : null}
      {/* div+role over ul/li because keyboard navigation is driven by Lexical's
 typeahead controller (arrow keys, enter, escape), not by Tab. The
 listbox/option roles preserve the screen-reader semantics without
 dragging in semantic <ul>/<li> structure that Biome's a11y rules
          (correctly) treat as non-interactive. */}
      <div
        role="listbox"
        aria-label={title}
        className="min-h-0 overflow-y-auto overscroll-contain"
      >
        {options.map((opt, i) => {
          const active = i === selectedIndex
          const section = getOptionSection?.(opt) ?? null
          const previous =
            i > 0 ? (getOptionSection?.(options[i - 1]) ?? null) : null
          return (
            <Fragment key={getOptionKey(opt)}>
              {section && section.key !== previous?.key ? (
                <div role="presentation" className={headClass}>
                  <span className="truncate">{section.label}</span>
                </div>
              ) : null}
              <div
                role="option"
                tabIndex={-1}
                aria-selected={active}
                ref={(el) => opt.setRefElement(el)}
                onMouseEnter={() => setHighlightedIndex(i)}
                onMouseDown={(e) => {
                  e.preventDefault()
                  selectOptionAndCleanUp(opt)
                }}
                className={cn(
                  'flex min-h-9 cursor-pointer items-center gap-2.5 rounded-md px-3 py-1.5 pointer-coarse:min-h-control-touch',
                  active && 'bg-surface-selected',
                )}
              >
                {renderOption(opt)}
              </div>
            </Fragment>
          )
        })}
      </div>
      {footer ? (
        <div
          role="status"
          className="flex min-h-9 shrink-0 items-center gap-2.5 px-3 text-sm text-ink-faint pointer-coarse:min-h-control-touch"
        >
          {busy ? (
            <Loader2
              aria-hidden
              className="size-4 shrink-0 motion-safe:animate-spin"
            />
          ) : null}
          {footer}
        </div>
      ) : null}
    </div>
  )
}

const headClass =
  'flex h-7.5 min-w-0 items-center gap-3 px-3 text-body text-ink-faint'
