import type { MenuOption } from '@lexical/react/LexicalTypeaheadMenuPlugin'
import { type ReactNode, useId, useLayoutEffect, useRef } from 'react'
import { Eyebrow } from '@/components/ui/Eyebrow'
import { cn } from '@/lib/utils'
import { MenuRows } from './MenuRows'

/**
 * Shared typeahead dropdown chrome for the composer's `/`, `@`, and `#`
 * menus: the listbox, the optional section header, the one-line rows with
 * their selection styling, and the placement.
 *
 * Lexical positions its anchor div just below the caret and re-sets its
 * `style.top/left` on every scroll, resize and edit. Rather than fight
 * that, we layer a `transform` on the anchor so Lexical's repositioning
 * keeps working while we decide where the menu really goes:
 *
 * - With a `frameEl` (the composer card) the menu takes the card's width
 *  and left edge and hangs just above it — or below it when the card
 *  sits near the top of the viewport — so a long list never covers the
 *  text being typed and always reads as part of the composer.
 * - Without one it stays caret-anchored and only flips above the caret
 *  when it would otherwise hang off the bottom of the page (Lexical's own
 *  flip needs room WITHIN the editor root, which a short composer never
 *  has).
 */

interface FlipMenuProps<T extends MenuOption> {
  anchorEl: HTMLElement
  /** The composer card: the menu takes its width and left edge. */
  frameEl?: HTMLElement | null
  /** Uppercased section label, e.g. "files". Omit for none. */
  header?: string
  /** A 14px title naming what the menu lists ("Skills"), above the rows. */
  title?: ReactNode
  /** Quiet text at the title's end (a count). */
  titleMeta?: ReactNode
  /** Row height: `sm` 28px one-line mono rows, `md` 32px for 14px text. */
  rowSize?: 'sm' | 'md'
  /** A quiet status line under the rows ("searching files…"). */
  footer?: ReactNode
  options: T[]
  selectedIndex: number | null
  selectOptionAndCleanUp: (option: T) => void
  setHighlightedIndex: (index: number) => void
  getOptionKey: (option: T) => string
  /** Listed in quiet ink and not to be picked; the row says why. */
  isDisabled?: (option: T) => boolean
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
  /** A glyph before the label (a provider's icon). */
  icon?: ReactNode
}

const GAP = 8
const SAFE = 12

/** Top of the composer's whole stack: the layers that sit above the card
 * (the folder tray, the queued messages) belong to the input too, so the
 * menu hangs above them instead of covering them. */
export function stackTop(frame: HTMLElement): number {
  let top = frame.getBoundingClientRect().top
  const shell = frame.closest('.composer-shell')
  if (!shell) return top
  top = Math.min(top, shell.getBoundingClientRect().top)
  const queue = shell.previousElementSibling
  if (queue?.classList.contains('composer-queue-layer'))
    top = Math.min(top, queue.getBoundingClientRect().top)
  return top
}

export function FlipMenu<T extends MenuOption>({
  anchorEl,
  frameEl,
  header,
  title,
  titleMeta,
  rowSize = 'sm',
  footer,
  options,
  selectedIndex,
  selectOptionAndCleanUp,
  setHighlightedIndex,
  getOptionKey,
  isDisabled,
  renderOption,
  getOptionSection,
}: FlipMenuProps<T>) {
  const menuRef = useRef<HTMLDivElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const titleId = useId()

  /* Re-run on options.length so the menu repositions when the option count
 changes (the menu's height shifts and the flip threshold may cross). */
  // biome-ignore lint/correctness/useExhaustiveDependencies: options.length is a trigger, not read in the effect body.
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
      const anchorHeight = anchorEl.offsetHeight
      let next = ''
      if (frameEl) {
        const frame = frameEl.getBoundingClientRect()
        const width = `${Math.round(frame.width)}px`
        if (menu.style.width !== width) menu.style.width = width
        const menuHeight = menu.offsetHeight
        const above = stackTop(frameEl) - GAP - menuHeight
        const top = above >= SAFE ? above : frame.bottom + GAP
        const dx = Math.round(frame.left - anchorLeft)
        const dy = Math.round(top - anchorTop)
        next = `translate(${dx}px, ${dy}px)`
      } else {
        const menuHeight = menu.getBoundingClientRect().height
        next =
          anchorTop + menuHeight > window.innerHeight - SAFE
            ? `translateY(-${menuHeight + anchorHeight + GAP}px)`
            : ''
      }
      /* Guard against the MutationObserver → setter → MutationObserver loop. */
      if (anchorEl.style.transform !== next) anchorEl.style.transform = next
    }
    adjust()
    const mo = new MutationObserver(adjust)
    mo.observe(anchorEl, { attributes: true, attributeFilter: ['style'] })
    const ro = new ResizeObserver(adjust)
    if (menuRef.current) ro.observe(menuRef.current)
    if (frameEl) ro.observe(frameEl)
    window.addEventListener('resize', adjust)
    document.addEventListener('scroll', adjust, true)
    return () => {
      mo.disconnect()
      ro.disconnect()
      window.removeEventListener('resize', adjust)
      document.removeEventListener('scroll', adjust, true)
      anchorEl.style.transform = ''
    }
  }, [anchorEl, frameEl, options.length])

  return (
    <div
      ref={menuRef}
      className="flex w-75 max-h-[min(50vh,352px)] flex-col overflow-hidden rounded-md bg-popover font-inter text-sm shadow-floating ring-1 ring-popover-edge"
    >
      {title ? (
        <div className="flex shrink-0 items-baseline justify-between gap-3 px-3 pt-2.5 pb-1">
          <span
            id={titleId}
            className="truncate font-inter text-sm font-medium text-foreground"
          >
            {title}
          </span>
          {titleMeta != null ? (
            <span className="shrink-0 font-inter text-xs text-muted-foreground tabular-nums">
              {titleMeta}
            </span>
          ) : null}
        </div>
      ) : null}
      {header ? (
        <Eyebrow as="div" size="lg" className="shrink-0 bg-paper-2 px-3 py-1">
          {header}
        </Eyebrow>
      ) : null}
      {/* div+role over ul/li because keyboard navigation is driven by Lexical's
 typeahead controller (arrow keys, enter, escape), not by Tab. The
 listbox/option roles preserve the screen-reader semantics without
 dragging in semantic <ul>/<li> structure that Biome's a11y rules
          (correctly) treat as non-interactive. */}
      <div
        ref={listRef}
        role="listbox"
        aria-labelledby={title ? titleId : undefined}
        className={cn('min-h-0 overflow-y-auto', options.length > 0 && 'py-1')}
      >
        <MenuRows
          scroller={listRef}
          count={options.length}
          rowHeight={rowSize === 'md' ? 32 : 28}
          active={selectedIndex ?? -1}
          keyOf={(i) => getOptionKey(options[i])}
        >
          {(i, of) => {
            const opt = options[i]
            const active = i === selectedIndex
            const section = getOptionSection?.(opt) ?? null
            const previous =
              i > 0 ? (getOptionSection?.(options[i - 1]) ?? null) : null
            const header =
              section && section.key !== previous?.key ? (
                <div
                  role="presentation"
                  className={cn(
                    'mx-1 flex items-center gap-1.5 px-2 py-1 font-inter text-xs font-medium text-ink-faint',
                    i > 0 && 'mt-1 border-t border-border',
                  )}
                >
                  {section.icon}
                  <span className="truncate">{section.label}</span>
                </div>
              ) : null
            return (
              <>
                {header}
                <div
                  role="option"
                  // The id Lexical names in the editor's aria-activedescendant.
                  id={`typeahead-item-${i}`}
                  tabIndex={-1}
                  aria-selected={active}
                  aria-disabled={isDisabled?.(opt) || undefined}
                  aria-posinset={of && i + 1}
                  aria-setsize={of}
                  ref={(el) => opt.setRefElement(el)}
                  // Not on enter: a menu that opens under a resting pointer
                  // would hand it the row that Enter picks.
                  onMouseMove={(e) => {
                    if (active || (e.movementX === 0 && e.movementY === 0))
                      return
                    setHighlightedIndex(i)
                  }}
                  onMouseDown={(e) => {
                    e.preventDefault()
                    selectOptionAndCleanUp(opt)
                  }}
                  className={cn(
                    'mx-1 flex cursor-pointer items-center gap-2 rounded-sm px-2 transition-colors',
                    rowSize === 'md' ? 'h-control-md' : 'h-7',
                    active ? 'bg-surface-hover' : 'hover:bg-surface-hover',
                    isDisabled?.(opt) && 'cursor-default opacity-60',
                  )}
                >
                  {renderOption(opt)}
                </div>
              </>
            )
          }}
        </MenuRows>
      </div>
      {footer ? (
        <div
          role="status"
          className={cn(
            'shrink-0 px-3 py-1 font-mono text-xs text-ink-faint',
            options.length > 0 && 'border-t border-border',
          )}
        >
          {footer}
        </div>
      ) : null}
    </div>
  )
}
