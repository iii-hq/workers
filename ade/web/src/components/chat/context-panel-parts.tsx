/**
 * What every section of the Context panel is made of: the card with its
 * folding header, the row, and "Show N more".
 */
import uiClasses from '@iii-dev/console-ui/ui-classes'
import { ChevronDown } from '@iii-workers/icons'
import {
  type ButtonHTMLAttributes,
  type CSSProperties,
  createContext,
  forwardRef,
  type ReactNode,
  useContext,
} from 'react'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { Pressable } from '@/components/ui/Pressable'
import { toggleGroup, useFoldedGroups } from '@/lib/context-groups'
import { cn } from '@/lib/utils'
import { ReorderHandle, type ReorderTarget } from './ReorderHandle'

/**
 * Coloured trailing text is a plain span: the tree recipe's `__meta` class
 * sets its own colour unlayered, so a colour utility on it would lose.
 */
export const deltaClassName = 'font-mono text-meta leading-4 tabular-nums'

/** Moves a section among the others; absent outside the Context panel. */
export const SectionMover = createContext<
  ((id: string, target: ReorderTarget) => void) | null
>(null)

/**
 * A section card whose header folds it. Folded, the header keeps a one-line
 * brief of what is inside, so a failing check or a running agent stays in
 * sight. Its handle moves it among the others. Which sections are folded,
 * and where they go, is remembered in this browser, for every chat.
 */
export function Section({
  id,
  label,
  source,
  count,
  extra,
  brief,
  hidden,
  keepMounted,
  action,
  children,
}: {
  id: string
  label: string
  /** A control beside the header ("+ New"), outside its fold button. */
  action?: ReactNode
  /** The worker that adds it. */
  source?: string
  count?: number
  extra?: ReactNode
  brief?: ReactNode
  /** Left out for now, its body still mounted (a worker's, while empty). */
  hidden?: boolean
  /** Keep the body mounted while folded, so a worker's summary keeps up. */
  keepMounted?: boolean
  children: ReactNode
}) {
  const open = !useFoldedGroups().has(id)
  const onMove = useContext(SectionMover)
  return (
    <section
      aria-label={label}
      data-reorder-item={id}
      hidden={hidden}
      className={cn(
        'group/section flex shrink-0 flex-col rounded-lg border border-card-edge bg-card data-[dragging]:relative data-[dragging]:z-10 data-[dragging]:shadow-floating data-[dragging]:ring-1 data-[dragging]:ring-ring/50',
        open && 'pb-1',
      )}
    >
      <div className="flex items-center gap-0.5 pr-1">
        <Pressable
          aria-expanded={open}
          onClick={() => toggleGroup(id)}
          className={cn(
            uiClasses.listGroupLabel,
            'flex min-w-0 flex-1 items-center gap-2 rounded-sm text-left hover:text-ink pointer-coarse:min-h-control-touch',
            // Folded, the header is the whole card: room to read and to hit.
            // Important: the recipe's padding is unlayered and would win.
            !open && 'py-2.5!',
          )}
        >
          <span className="min-w-0 truncate">{label}</span>
          {source ? (
            <span className="shrink-0 font-mono text-meta font-normal text-ink-ghost">
              {source}
            </span>
          ) : null}
          <span className="flex min-w-0 flex-1 items-center gap-1.5 overflow-hidden text-meta font-normal whitespace-nowrap">
            {open ? null : brief}
          </span>
          {extra}
          {count !== undefined ? (
            <span className="font-mono text-meta font-normal text-ink-ghost tabular-nums">
              {count}
            </span>
          ) : null}
          <ChevronDown
            aria-hidden
            className={cn(
              'size-4 shrink-0 text-ink-ghost motion-safe:transition-transform',
              !open && '-rotate-90',
            )}
          />
        </Pressable>
        {action}
        {onMove ? (
          // The grip shows on the section's hover, while it drags, or when
          // the keyboard lands on it.
          <span className="flex opacity-0 group-hover/section:opacity-100 group-data-[dragging]/section:opacity-100 has-focus-visible:opacity-100 pointer-coarse:hidden">
            <ReorderHandle
              label={label}
              onMove={(target) => onMove(id, target)}
              className="size-7"
            />
          </span>
        ) : null}
      </div>
      {open || keepMounted ? (
        // Rows sit 6px in from the card's edge, so a hover or selected wash
        // never touches its border; the inset tokens give the 6px back, so
        // the text still lines up with the header above it.
        <div
          hidden={!open}
          className={cn(
            uiClasses.tree,
            'mx-1.5 [--iii-ui-tree-inset:4px] [--iii-ui-tree-trailing:6px]',
          )}
        >
          {children}
        </div>
      ) : null}
    </section>
  )
}

export interface RowProps
  extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'title'> {
  icon: ReactNode
  /** Glyph tone (`SubagentColor`) for an identity mark. */
  color?: string
  label: ReactNode
  /** Quiet text right after the label, such as a folder's parent path. */
  suffix?: string
  /** The suffix is a path: it is middle-truncated, keeping both ends. */
  suffixIsPath?: boolean
  mono?: boolean
  /** A second line under the label (pull requests). */
  description?: ReactNode
  /** Status at the row's end. With `actions` it yields to them on hover. */
  meta?: ReactNode
  /** Revealed on hover and focus, in place of `meta`. */
  actions?: ReactNode
  title?: string
  ariaLabel?: string
  onActivate?: () => void
}

/** A two-line row keeps the recipe's padding and grows to the list height. */
const TWO_LINE_ROW = { '--iii-ui-tree-row': '2.75rem' } as CSSProperties

/**
 * One tree row. Without actions it is the button itself (and can be a menu
 * trigger). With actions the row is a plain frame holding the activating
 * button and the action buttons side by side: buttons never nest, and the
 * recipe's hover hides only the metadata the actions replace.
 */
export const Row = forwardRef<HTMLButtonElement, RowProps>(function Row(
  {
    icon,
    color,
    label,
    suffix,
    suffixIsPath,
    mono,
    description,
    meta,
    actions,
    title,
    ariaLabel,
    onActivate,
    onClick,
    className,
    style,
    ...rest
  },
  ref,
) {
  const labelNode = (
    <span
      className={cn(
        uiClasses.treeItemLabel,
        'text-ink',
        mono && 'font-mono text-xs',
      )}
    >
      {label}
      {suffix ? (
        <span className="ml-2 font-mono text-meta font-normal text-ink-ghost">
          {suffix}
        </span>
      ) : null}
    </span>
  )
  // A path beside the name (the folder's parent) keeps its start and its
  // last folder when the row is narrow, instead of losing its end.
  const pathLabelNode =
    suffix && suffixIsPath ? (
      <span
        className={cn(
          uiClasses.treeItemLabel,
          'flex min-w-0 items-baseline gap-2 text-ink',
        )}
      >
        <span className="min-w-0 shrink-0 truncate">{label}</span>
        <MiddleTruncatePath
          keepMono
          path={suffix}
          title={title ?? suffix}
          variant="meta"
        />
      </span>
    ) : null
  const body = (
    <>
      <span className={uiClasses.treeItemIcon} data-color={color}>
        {icon}
      </span>
      {description ? (
        <span className="flex min-w-0 flex-1 flex-col">
          {pathLabelNode ?? labelNode}
          <span className="flex min-w-0 items-center gap-1.5 truncate text-meta font-normal text-ink-faint">
            {description}
          </span>
        </span>
      ) : (
        (pathLabelNode ?? labelNode)
      )}
    </>
  )
  const activate: RowProps['onClick'] = (event) => {
    onClick?.(event)
    if (!event.defaultPrevented) onActivate?.()
  }
  if (!actions) {
    return (
      <Pressable
        ref={ref}
        title={title}
        aria-label={ariaLabel}
        className={cn(uiClasses.treeItem, className)}
        style={description ? { ...TWO_LINE_ROW, ...style } : style}
        onClick={activate}
        {...rest}
      >
        {body}
        {meta ? (
          <span className="ml-auto flex shrink-0 items-center gap-1.5 pl-2 text-ink-ghost">
            {meta}
          </span>
        ) : null}
      </Pressable>
    )
  }
  return (
    <div
      className={cn(uiClasses.treeItem, className)}
      style={description ? { ...TWO_LINE_ROW, ...style } : style}
    >
      <Pressable
        ref={ref}
        title={title}
        aria-label={ariaLabel}
        className="flex min-w-0 flex-1 items-center self-stretch rounded-sm text-left"
        onClick={activate}
        {...rest}
      >
        {body}
      </Pressable>
      <span className={cn(uiClasses.treeItemTrailing, 'text-ink-ghost')}>
        {meta}
        <span className={uiClasses.treeItemActions}>{actions}</span>
      </span>
    </div>
  )
})

export function ShowMore({
  hidden,
  expanded,
  total,
  cap,
  onToggle,
}: {
  hidden: number
  expanded: boolean
  total: number
  cap: number
  onToggle: () => void
}) {
  // "Show less" only once something was actually folded away.
  if (hidden === 0 && !(expanded && total > cap + 1)) return null
  return (
    <Pressable
      className={uiClasses.treeItem}
      aria-expanded={expanded}
      onClick={onToggle}
    >
      <span className={uiClasses.treeItemIcon} />
      <span className={cn(uiClasses.treeItemLabel, 'text-xs')}>
        {expanded ? 'Show less' : `Show ${hidden} more`}
      </span>
      <span className={uiClasses.treeItemTrailing}>
        <ChevronDown
          aria-hidden
          className={cn('size-4 text-ink-ghost', expanded && 'rotate-180')}
        />
      </span>
    </Pressable>
  )
}
