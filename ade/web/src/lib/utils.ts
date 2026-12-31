import type { ClassValue } from 'clsx'
import { createCn } from 'cn/config'

/*
 * The one class merger. It knows the design tokens index.css adds to the
 * Tailwind theme, so a later class wins over an earlier one of the same
 * kind: `h-control-lg` replaces `h-control-md`, `text-body` replaces
 * `text-sm`, `rounded-field` replaces `rounded-md`. Unregistered, a token
 * class is kept beside the class it should replace (or read as a colour,
 * like `text-meta`), and the CSS order decides which one shows.
 */
const merge = createCn({
  extend: {
    theme: {
      spacing: [
        'control-xs',
        'control-sm',
        'control-md',
        'control-lg',
        'control-touch',
        'row-sm',
        'row-md',
        'row-lg',
        'row-xl',
        'gutter',
        'section-x',
        'section-y',
      ],
      radius: ['field', 'composer'],
      text: ['meta', 'body'],
    },
    classGroups: {
      'font-size': [{ text: ['meta', 'body'] }],
      'font-weight': ['weight-row', 'weight-nav-title'],
      'text-color': [
        {
          'ink-row': ['', 'ink', 'muted-foreground'],
          'ink-selected': ['foreground', 'sidebar-accent-foreground'],
        },
      ],
    },
  },
})

export function cn(...inputs: ClassValue[]) {
  return merge(...inputs)
}
