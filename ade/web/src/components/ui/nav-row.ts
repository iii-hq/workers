import { cva, type VariantProps } from 'class-variance-authority'

/**
 * One row recipe for every navigation column (chats, workers, settings):
 * the shadcn sidebar menu button's look — the surface-hover wash on
 * hover and the chosen one's fill on the active row, `sidebar-ring` focus — without its
 * provider, because the console's columns live inside `PageSidebar`
 * (resizable, collapsible, a drawer on phones), which the shadcn shell
 * does not do. Mark the current row with `data-active`. In a search driven
 * from its box, `aria-selected` is the row under the arrow keys: on the
 * current one it steps up once, as under the pointer.
 */
export const navRowVariants = cva(
  'group/row flex w-full min-w-0 items-center gap-2 overflow-hidden rounded-md px-2 text-left text-sm ink-row-muted-foreground outline-none transition-colors duration-[var(--motion-duration-control)] ease-[var(--motion-ease-standard)] hover:bg-surface-hover hover:text-sidebar-accent-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring disabled:pointer-events-none disabled:opacity-50 aria-disabled:pointer-events-none aria-disabled:opacity-50 data-active:bg-selected data-active:[background-image:linear-gradient(var(--color-selected-line)_0_0)] data-active:[background-size:var(--selected-bar)_100%] data-active:bg-no-repeat data-active:hover:bg-selected-hover data-active:aria-selected:bg-selected-hover data-active:[font-weight:var(--selected-weight,var(--font-weight-medium))] data-active:ink-selected-sidebar-accent-foreground [&_svg]:shrink-0 [&_svg:not([class*=size-])]:size-4',
  {
    variants: {
      size: {
        sm: 'h-row-sm text-xs',
        default: 'h-row-md text-sm',
        /** Rows of two lines, or a touch surface. */
        lg: 'h-12 text-base',
        /** Height from the content (a title with a detail line under it). */
        auto: 'min-h-row-md py-1.5',
      },
    },
    defaultVariants: { size: 'default' },
  },
)

export type NavRowVariants = VariantProps<typeof navRowVariants>
