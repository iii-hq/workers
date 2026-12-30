import { Button as ButtonPrimitive } from '@base-ui/react/button'
import { cva, type VariantProps } from 'class-variance-authority'
import { part } from '@/lib/parts'
import { cn } from '@/lib/utils'

/*
 * The console's one button: every clickable control that looks like a
 * button is this component with a `variant` and a `size`, never a
 * hand-made <button>. Change a look here (or a token in index.css) and
 * every button in the app follows.
 *
 * variant  default      the primary action, solid accent
 *          secondary    cancel / the alternative, hairline card fill
 *          destructive  delete / remove, solid alert
 *          ghost        toolbar chrome in full ink
 *          quiet        toolbar chrome resting in the faint ink
 *          hairline     an outline on no fill, faint ink (search pills, prompts)
 *          muted        a soft surface fill (chips on the canvas)
 *          link         inline text action
 * size     xs sm default lg touch           text buttons
 *          icon-xs icon-sm icon icon-lg     square icon buttons
 *          icon-touch                       an icon under a finger
 * Heights come from `--spacing-control-*` (24 / 28 / 32 / 36 / 44), so a
 * button lines up with an input or a select of the same size. A phone
 * draws the same heights as the desktop (a touch step-up made Cancel/Save
 * pairs look like slabs): the 44px a thumb needs is an invisible ::after
 * around the button instead, so it looks the same and still takes a
 * thumb. Pick `touch` / `icon-touch` only where a 44px face is meant. Inline xs actions
 * keep their row's hit-span. `ghost` and `quiet` show `aria-pressed` as the selected wash,
 * so a toggle is the same Button with `aria-pressed`. `outline` is a
 * legacy alias of `secondary`.
 */
// The preset's outline button: a border-border hairline on the page in
// light, the input stroke and a translucent input fill in the dark.
const secondary =
  'border-border bg-background text-foreground shadow-xs hover:bg-surface-hover aria-expanded:bg-surface-selected dark:border-input dark:bg-input/30 dark:hover:bg-input/50'

const buttonVariants = cva(
  "group/button relative inline-flex shrink-0 items-center justify-center rounded-field border border-transparent bg-clip-padding font-inter text-sm font-medium whitespace-nowrap transition-[color,background-color,border-color,box-shadow,translate,scale] duration-150 ease-out outline-none select-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30 active:not-aria-[haspopup]:translate-y-px disabled:pointer-events-none disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 pointer-coarse:after:absolute pointer-coarse:after:top-1/2 pointer-coarse:after:left-1/2 pointer-coarse:after:h-[max(100%,var(--spacing-control-touch))] pointer-coarse:after:w-[max(100%,var(--spacing-control-touch))] pointer-coarse:after:-translate-1/2",
  {
    variants: {
      variant: {
        // The focus border takes the fill's colour: the ring outside is the
        // one indicator, not a second rim inside it.
        default:
          'bg-primary text-primary-foreground shadow-xs inset-shadow-highlight hover:bg-primary/85 focus-visible:border-primary',
        secondary,
        outline: secondary,
        // A red wash with red ink, not a solid red slab: danger reads at a
        // glance without shouting over the primary action.
        destructive:
          'bg-destructive/10 text-destructive-ink hover:bg-destructive/15 focus-visible:border-destructive/40 focus-visible:ring-destructive/30 dark:bg-destructive/15 dark:hover:bg-destructive/25',
        ghost:
          'hover:bg-surface-hover hover:text-foreground aria-expanded:bg-surface-selected aria-expanded:text-foreground aria-pressed:bg-surface-selected aria-pressed:text-foreground',
        // A hairline outline on no fill, resting in the faint ink: the
        // header's Search pill, the composer's starter prompts.
        hairline:
          'border-border bg-transparent text-ink-faint hover:bg-surface-hover hover:text-ink aria-expanded:bg-surface-selected aria-expanded:text-ink dark:border-input',
        // A soft surface fill, for a chip-like action on the canvas.
        muted:
          'bg-muted text-foreground hover:bg-surface-active aria-expanded:bg-surface-selected',
        quiet:
          'text-ink-faint hover:bg-surface-hover hover:text-ink aria-expanded:bg-surface-selected aria-expanded:text-ink aria-pressed:bg-surface-selected aria-pressed:text-ink',
        link: 'text-primary underline-offset-4 hover:underline',
      },
      size: {
        default:
          'h-control-md gap-1.5 px-3 has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5',
        // Toolbar-only: 12px labels never carry an action.
        xs: "h-control-xs gap-1 rounded-sm px-2 text-xs in-data-[slot=button-group]:rounded-md has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&_svg:not([class*='size-'])]:size-3",
        sm: "h-control-sm gap-1 px-2.5 text-body has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 [&_svg:not([class*='size-'])]:size-3.5",
        lg: 'h-control-lg gap-1.5 px-4 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3',
        touch:
          'h-control-touch gap-2 px-4 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3',
        icon: 'size-control-md',
        'icon-xs':
          "size-control-xs rounded-sm in-data-[slot=button-group]:rounded-md [&_svg:not([class*='size-'])]:size-3",
        'icon-sm': 'size-control-sm',
        'icon-lg': 'size-control-lg',
        'icon-touch': 'size-control-touch',
      },
    },
    defaultVariants: {
      variant: 'default',
      size: 'default',
    },
  },
)

function Button({
  className,
  variant = 'default',
  size = 'default',
  ...props
}: ButtonPrimitive.Props & VariantProps<typeof buttonVariants>) {
  return (
    <ButtonPrimitive
      data-slot="button"
      {...part('button')}
      data-variant={variant ?? undefined}
      data-size={size ?? undefined}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  )
}

export { Button, buttonVariants }
