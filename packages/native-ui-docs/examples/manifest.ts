/**
 * The live examples: one native-ui app per `examples/<id>.tsx`, compiled at
 * build time and run in the browser preview. The first example of a
 * component is its main one (the top of its page); the others follow it.
 */

export interface ExampleMeta {
  /** The file name without `.tsx`, and the bundle's name. */
  id: string
  title: string
  /** The catalogue type it shows (`ListRow`), for a component page. */
  component?: string
  /** For the examples that are not about one component. */
  topic?: 'composite' | 'api'
  /** One sentence for the page. */
  description: string
  /** The preview's height in px (default 440). */
  height?: number
  /** Best seen in a wide window (≥ 720 px): the preview may start wide when the page has room. */
  wide?: boolean
  /** A Home widget (catalogue 4): the preview draws this widget of the app in a cell, at one of `sizes`. */
  widget?: { id: string; sizes: ('S' | 'M' | 'L' | 'XL')[] }
}

export const DEFAULT_HEIGHT = 440

export const EXAMPLES: ExampleMeta[] = [
  // ── Layout ────────────────────────────────────────────────────────────────
  {
    id: 'column',
    title: 'Column',
    component: 'Column',
    description: 'Children top to bottom, with gap, align across and justify along.',
  },
  {
    id: 'row',
    title: 'Row',
    component: 'Row',
    description: 'Children side by side: a weighted child takes the rest; align, justify and wrap.',
    height: 520,
  },
  {
    id: 'box',
    title: 'Box',
    component: 'Box',
    description: 'Children stacked on top of each other, placed with one of nine positions.',
  },
  {
    id: 'scroll',
    title: 'Scroll',
    component: 'Scroll',
    description: 'A vertical Scroll with pull to refresh under a horizontal one of chips.',
  },
  {
    id: 'spacer',
    title: 'Spacer',
    component: 'Spacer',
    description: 'Fixed room between groups, or all the room left to push a child to the end.',
  },
  {
    id: 'divider',
    title: 'Divider',
    component: 'Divider',
    description: 'Hairlines across a Column, inset past icons, and vertical in a Row.',
  },
  {
    id: 'divider-now',
    title: 'The line of now',
    component: 'Divider',
    description: 'Catalogue 5: the present between the rows of a schedule, with its time.',
  },

  // ── Content ───────────────────────────────────────────────────────────────
  {
    id: 'text',
    title: 'Text',
    component: 'Text',
    description: 'Roles, tones, maxLines with the three overflows, align, onPress and selectable.',
    height: 520,
  },
  {
    id: 'text-roles',
    title: 'Every role and tone',
    component: 'Text',
    description: 'All thirteen roles and all ten tones, as the app draws them.',
    height: 620,
  },
  {
    id: 'icon',
    title: 'Icon',
    component: 'Icon',
    description: 'Names from the catalogue set, sizes, tones and named hues.',
    height: 520,
  },
  {
    id: 'badge',
    title: 'Badge',
    component: 'Badge',
    description: 'Variants, icons and hues, and a badge in a card header.',
  },
  {
    id: 'status-dot',
    title: 'StatusDot',
    component: 'StatusDot',
    description: 'A dot per state, pulsing while something runs, in sizes and hues.',
  },
  {
    id: 'spinner',
    title: 'Spinner',
    component: 'Spinner',
    description: 'Sizes and tones, and a spinner while a sync runs.',
  },
  {
    id: 'progress',
    title: 'Progress',
    component: 'Progress',
    description: 'A determinate bar, an indeterminate one, tones and an upload that fills.',
    height: 520,
  },
  {
    id: 'empty-state',
    title: 'EmptyState',
    component: 'EmptyState',
    description: 'A page with nothing in it yet, and an action that fills it.',
  },
  {
    id: 'image',
    title: 'Image',
    component: 'Image',
    description: 'A data-URI PNG, covered, contained and as rounded thumbnails.',
  },
  {
    id: 'status-panel',
    title: 'StatusPanel',
    component: 'StatusPanel',
    description: 'Info, success, warn and alert banners, with Dismiss and Retry actions.',
  },
  {
    id: 'markdown',
    title: 'Markdown',
    component: 'Markdown',
    description: 'Headings, lists, a table and code; links come back to the app through onLink.',
    height: 560,
  },

  // ── Inputs ────────────────────────────────────────────────────────────────
  {
    id: 'button',
    title: 'Button',
    component: 'Button',
    description: 'A counter, a loading save, icons, a long press, small and disabled buttons.',
    height: 520,
  },
  {
    id: 'button-kinds',
    title: 'Every kind',
    component: 'Button',
    description: 'All six kinds, regular, with an icon, small and disabled.',
    height: 620,
  },
  {
    id: 'icon-button',
    title: 'IconButton',
    component: 'IconButton',
    description: 'Toggles with active, sizes, tones, and one in the page actions.',
  },
  {
    id: 'text-field',
    title: 'TextField',
    component: 'TextField',
    description: 'Labels, hints, a validation error, keyboards, submit, mono and several lines.',
    height: 600,
  },
  {
    id: 'switch',
    title: 'Switch',
    component: 'Switch',
    description: 'Settings that depend on each other, a disabled one, and one the app does not take.',
  },
  {
    id: 'segmented',
    title: 'Segmented',
    component: 'Segmented',
    description: 'Text options, options with icons, and a compact one.',
  },
  {
    id: 'chip',
    title: 'Chip',
    component: 'Chip',
    description: 'Filter chips that toggle, tones, and hues to pick an agent color.',
  },
  {
    id: 'checkbox',
    title: 'Checkbox',
    component: 'Checkbox',
    description: 'A to-do list with strike-through and an All box that goes indeterminate.',
  },

  // ── Collections ───────────────────────────────────────────────────────────
  {
    id: 'list',
    title: 'List',
    component: 'List',
    description: 'Runs from a createList source: two templates, item presses, load more, header, footer and empty.',
    height: 520,
  },
  {
    id: 'list-drag',
    title: 'Drag and drop',
    component: 'List',
    description: 'Two Lists in one dragGroup: reorder or move tasks between them with onDrop.',
    height: 520,
  },
  {
    id: 'list-row',
    title: 'ListRow',
    component: 'ListRow',
    description: 'Selected rows with chevrons, leading and trailing nodes, a Switch and a danger row.',
    height: 520,
  },
  {
    id: 'list-row-time',
    title: 'Rows with a time',
    component: 'ListRow',
    description: 'Catalogue 5: a time column written by the host, a hue dot, and a tree of rows that opens.',
    height: 480,
  },
  {
    id: 'card',
    title: 'Card',
    component: 'Card',
    description: 'Pressable plan cards with selected, and the seven tones.',
    height: 560,
  },
  {
    id: 'lanes',
    title: 'Lanes',
    component: 'Lanes',
    description: 'Three lanes of tickets: columns in a wide window, tabs in a compact one.',
    height: 520,
    wide: true,
  },

  // ── Rich content (catalogue 3) ────────────────────────────────────────────
  {
    id: 'avatar',
    title: 'Avatar',
    component: 'Avatar',
    description: 'Initials and colors from names, an image, icons, shapes, sizes and status dots.',
    height: 520,
  },
  {
    id: 'timestamp',
    title: 'Timestamp',
    component: 'Timestamp',
    description: 'Every style, formatted and kept current by the host, and a running timer.',
  },
  {
    id: 'code-view',
    title: 'CodeView',
    component: 'CodeView',
    description: 'TSX with line numbers and marked lines, a diff, and Rust with and without wrap.',
    height: 560,
  },

  // ── Data (catalogue 3) ────────────────────────────────────────────────────
  {
    id: 'stat',
    title: 'Stat',
    component: 'Stat',
    description: 'Dashboard tiles with units, deltas, details and line, bar and area sparklines.',
  },
  {
    id: 'stat-backdrop',
    title: 'The series as the backdrop',
    component: 'Stat',
    description: 'chart="backdrop" in a widget cell at S, M and L: the chart fills what the text leaves.',
    height: 420,
    widget: { id: 'load', sizes: ['S', 'M', 'L'] },
  },
  {
    id: 'stat-control',
    title: 'Stat with a control',
    component: 'Stat',
    description: 'Catalogue 5: a Switch in the control slot and a Slider or a Meter in the footer.',
  },
  {
    id: 'chart',
    title: 'Chart',
    component: 'Chart',
    description: 'Latency of two services as a line, an area or bars, with an SLO threshold and a readout.',
    height: 480,
  },
  {
    id: 'chart-curve',
    title: 'Smooth or straight',
    component: 'Chart',
    description: 'curve smooth (the default) against straight, the fading area fill, and gaps.',
    height: 700,
  },
  {
    id: 'chart-bars',
    title: 'Bar charts',
    component: 'Chart',
    description: 'One series, two side by side, and a fixed 0 to 100 range with a threshold.',
    height: 560,
  },
  {
    id: 'chart-live',
    title: 'Bar charts, catalogue 5',
    component: 'Chart',
    description: 'A tone per bar, a selected bar, an opposed stack and live buckets that move on the host.',
    height: 560,
  },
  {
    id: 'gauge',
    title: 'Gauge',
    component: 'Gauge',
    description: 'Rings and half rings that turn warning and danger past their thresholds.',
  },
  {
    id: 'meter',
    title: 'Meter',
    component: 'Meter',
    description: 'Disk use, test results and a context window, with legends.',
  },
  {
    id: 'meter-select',
    title: 'A Meter to tap',
    component: 'Meter',
    description: 'Catalogue 5: a tap on a segment filters, another takes the filter off.',
  },
  {
    id: 'steps',
    title: 'Steps',
    component: 'Steps',
    description: 'A plan that advances, every state down a rail, and a compact row.',
    height: 560,
  },
  {
    id: 'waveform',
    title: 'Waveform',
    component: 'Waveform',
    description: 'A recording that plays and seeks, with a marker, and waveforms in hues.',
  },

  // ── Time and data (catalogue 5) ───────────────────────────────────────────
  {
    id: 'slider',
    title: 'Slider',
    component: 'Slider',
    description:
      'A rollout that shows while it moves and saves when it stops, versions as marks, and two that take no touch.',
  },
  {
    id: 'time-picker',
    title: 'TimePicker',
    component: 'TimePicker',
    description: 'A time every 5 minutes, a date in a range, and a date and time with nothing chosen yet.',
  },
  {
    id: 'sentence',
    title: 'Sentence',
    component: 'Sentence',
    description: 'A schedule as words: a tap on a gap opens chips or a TimePicker under it.',
  },
  {
    id: 'data-grid',
    title: 'DataGrid',
    component: 'DataGrid',
    description: 'Orders sorted by a title and filtered by a column summary, with an empty state.',
    height: 560,
  },
  {
    id: 'countdown',
    title: 'Countdown',
    component: 'Countdown',
    description: 'A ring, digits, words and a bar to the same moment, and one that ends every few seconds.',
  },
  {
    id: 'timeline',
    title: 'Timeline',
    component: 'Timeline',
    description: "Today's schedules: a band with a failure, runs past and to come, a highlight and a note.",
    height: 480,
  },
  {
    id: 'dial',
    title: 'Dial',
    component: 'Dial',
    description: "A day's marks with a hand to turn, the clock's hand, and an empty face.",
    height: 520,
  },
  {
    id: 'heat-grid',
    title: 'HeatGrid',
    component: 'HeatGrid',
    description: 'What starts when, by day and hour, and a load by level.',
    height: 520,
  },
  {
    id: 'value-view',
    title: 'ValueView',
    component: 'ValueView',
    description: 'An order edited against what is saved: a choice, a time, decimals, a nested object.',
    height: 560,
  },
  {
    id: 'diff',
    title: 'Diff',
    component: 'Diff',
    description: 'Five changes inline and as a block, one path only, a key created and one deleted.',
    height: 520,
  },
  {
    id: 'treemap',
    title: 'Treemap',
    component: 'Treemap',
    description: 'Storage by scope: a tap selects a tile, another goes inside.',
  },
  {
    id: 'flow',
    title: 'Flow',
    component: 'Flow',
    description: 'Who writes to which scope, and who listens to it, with a node selected.',
    height: 480,
  },

  // ── Page chrome and high level ────────────────────────────────────────────
  {
    id: 'page',
    title: 'Page',
    component: 'Page',
    description: 'Actions, a top and a bottom slot, a pushed page and a modal one.',
    height: 520,
  },
  {
    id: 'list-detail',
    title: 'ListDetail',
    component: 'ListDetail',
    description: 'An inbox: side by side in a wide window, the message over the list in a compact one.',
    height: 520,
    wide: true,
  },
  {
    id: 'sheet',
    title: 'Sheet',
    component: 'Sheet',
    description: 'A new-ticket form in a sheet that slides up over the page.',
  },
  {
    id: 'remote-screen',
    title: 'RemoteScreen',
    component: 'RemoteScreen',
    description: "A worker's live browser screen and its wire (the web preview shows a placeholder).",
    height: 480,
  },

  // ── Home widgets (catalogue 4) ────────────────────────────────────────────
  {
    id: 'widget',
    title: 'Widget',
    component: 'Widget',
    description: 'A machine widget at each size: a per-size limit, Stats with their series behind them, a chart at XL.',
    height: 420,
    widget: { id: 'machine', sizes: ['S', 'M', 'L', 'XL'] },
  },

  // ── Composites ────────────────────────────────────────────────────────────
  {
    id: 'dashboard',
    title: 'Dashboard',
    topic: 'composite',
    description: 'Live service health: Stats, a Chart, a Gauge, a Meter and Steps fed by an observed function.',
    height: 640,
  },
  {
    id: 'board',
    title: 'Kanban board',
    topic: 'composite',
    description: 'Tickets from iii.call in Lanes, dragged between lanes or moved from an action menu.',
    height: 560,
    wide: true,
  },
  {
    id: 'chat',
    title: 'Chat',
    topic: 'composite',
    description: 'A bottom-anchored log that loads older messages, a composer, and a delete with Undo.',
    height: 560,
  },
  {
    id: 'settings',
    title: 'Settings',
    topic: 'composite',
    description: 'Switches, a Segmented and a TextField kept in iii.storage, with a confirmed reset.',
    height: 600,
  },

  // ── The iii API ───────────────────────────────────────────────────────────
  {
    id: 'api-call',
    title: 'iii.call and iii.on',
    topic: 'api',
    description: 'Calls that answer, take a while, fail, time out or are refused, and an observed function.',
    height: 560,
  },
  {
    id: 'api-nav',
    title: 'iii.nav',
    topic: 'api',
    description: 'Push a page for a result, go deep, replace a page, pop to the root, open a modal.',
  },
  {
    id: 'api-ui',
    title: 'iii.ui',
    topic: 'api',
    description: 'Toasts, a toast with Undo, an anchored action menu, confirm, prompt and focus.',
    height: 520,
  },
  {
    id: 'api-storage',
    title: 'iii.storage',
    topic: 'api',
    description: 'A counter that persists, and set, get, remove and keys on any key.',
    height: 520,
  },
  {
    id: 'api-env',
    title: 'iii.env',
    topic: 'api',
    description: 'The environment, reactive, and each change heard by iii.onEnv.',
  },
  {
    id: 'api-clipboard-url',
    title: 'Clipboard and URLs',
    topic: 'api',
    description: 'Copy text, open https and mailto URLs, and a scheme the SDK refuses.',
  },
]

/** The examples of a component (its main one first). */
export function examplesOf(component: string): ExampleMeta[] {
  return EXAMPLES.filter((e) => e.component === component)
}

/** The examples of a topic. */
export function examplesFor(topic: 'composite' | 'api'): ExampleMeta[] {
  return EXAMPLES.filter((e) => e.topic === topic)
}
