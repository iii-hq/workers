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
  topic?: 'composite' | 'api' | 'dashboard' | 'playground'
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
    id: 'scroll-snap',
    title: 'Stops at a child',
    component: 'Scroll',
    description: 'Catalogue 6: a drag comes to rest at a card, which onSelect says and at goes to.',
  },
  {
    id: 'tiles',
    title: 'Tiles',
    component: 'Tiles',
    description: 'Six tiles, two by two on a phone and in two rows when there is room; what is typed in one stays.',
    height: 560,
    wide: true,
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
    id: 'image-file',
    title: 'A file of the worker',
    component: 'Image',
    description:
      'Catalogue 6: a screenshot the app fetches itself, a part of it, a pointer where it was pressed, and zoom.',
    height: 520,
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
  {
    id: 'markdown-images',
    title: 'Pictures in the text',
    component: 'Markdown',
    description: 'Catalogue 6: the pictures it is given, by their address in the text, each a button.',
    height: 560,
  },

  // ── Media ─────────────────────────────────────────────────────────────────
  {
    id: 'video',
    title: 'Video',
    component: 'Video',
    description: 'A recording of the worker with marks on its bar, and rows that go to them.',
    height: 560,
  },
  {
    id: 'html-view',
    title: 'HtmlView',
    component: 'HtmlView',
    description: 'A published page with a slider of its own, in a sealed box; its link asks before it opens.',
  },
  {
    id: 'html-view-page',
    title: 'At a width of its own',
    component: 'HtmlView',
    description: 'Catalogue 7: a page laid out as a phone, a tablet or a computer, with handles that change its width.',
    height: 560,
  },

  // ── The canvas (catalogue 7) ──────────────────────────────────────────────
  {
    id: 'canvas',
    title: 'Canvas',
    component: 'Canvas',
    description:
      'Four screens, one being drawn and one to come, with notes, a bar by the selected one and steps of zoom.',
    height: 560,
  },
  {
    id: 'canvas-playing',
    title: 'A board that plays',
    component: 'Canvas',
    description: "A board's live page in its place, whose links go to the other boards.",
    height: 560,
  },
  {
    id: 'compare',
    title: 'Compare',
    component: 'Compare',
    description: 'A screen before and after a round, in the three modes, and on the two pages of a foldable.',
    height: 620,
  },
  {
    id: 'blocks',
    title: 'Blocks',
    component: 'Blocks',
    description: 'What is drawn and what is to come, as a line and as tiles, and more than fit.',
  },
  {
    id: 'blocks-hue',
    title: 'A block per ticket',
    component: 'Blocks',
    description: 'Catalogue 8: four states in one hue, squares to tap, one that waits for the person.',
  },
  {
    id: 'pin',
    title: 'Pin',
    component: 'Pin',
    description: 'The numbers of four notes, in their four states, beside their words.',
  },
  {
    id: 'ring',
    title: 'Ring',
    component: 'Ring',
    description: 'A project and its four milestones: tap an arc, and the middle says it.',
    height: 520,
  },
  {
    id: 'road',
    title: 'Road',
    component: 'Road',
    description: 'Three milestones, late, early and on the day, and a day more or less.',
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
    id: 'button-hold',
    title: 'Held',
    component: 'Button',
    description: 'Catalogue 6: a button that works while it is held, and cancels when the finger slides away.',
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
    id: 'message-field',
    title: 'MessageField',
    component: 'MessageField',
    description:
      'Marks and names that look as they will, a list of names at an @, a sign around what is selected, files.',
    height: 460,
  },
  {
    id: 'message-field-chat',
    title: 'In a conversation',
    component: 'MessageField',
    description:
      'What came with it for the other pieces: compact rows, full badges and faces, names in a Markdown, a quiet card, reactions with a number.',
    height: 640,
    wide: true,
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
  {
    id: 'lanes-folded',
    title: 'A lane folded to a strip',
    component: 'Lanes',
    description: 'Catalogue 8: a mark before each title, and Done as a strip that a tap opens.',
    height: 460,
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
    id: 'chart-ahead',
    title: 'What is still to come',
    component: 'Chart',
    description:
      'Catalogue 6: bars planned, hollow after the line of now; a voice whose bars turn solid as they are said.',
    height: 560,
  },
  {
    id: 'chart-way-ahead',
    title: 'The way ahead',
    component: 'Chart',
    description:
      'Catalogue 8: when it lands with more agents or fewer, how sure that is, and this week beside the last ones.',
    height: 620,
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
    id: 'meter-states',
    title: 'What is done of it',
    component: 'Meter',
    description: 'Catalogue 8: done, in review and in progress in the hue of each project.',
    height: 330,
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
  {
    id: 'waveform-mic',
    title: 'The microphone',
    component: 'Waveform',
    description: 'Catalogue 6: hold to talk; the app draws the sound and sends it to the worker.',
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
    id: 'data-grid-checked',
    title: 'Rows marked',
    component: 'DataGrid',
    description: 'Catalogue 6: a box per row, and a button for all those marked, also the ones a filter hides.',
    height: 520,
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
    id: 'timeline-spans',
    title: 'Projects and their milestones',
    component: 'Timeline',
    description: 'Catalogue 8: spans with what is done of them, one that will be late, one made of its tickets.',
    height: 460,
    wide: true,
  },
  {
    id: 'spine',
    title: 'Spine',
    component: 'Spine',
    description: 'What lands next, on a phone: done, today, a question to answer in place, two days to come.',
    height: 520,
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
    id: 'heat-grid-small',
    title: 'Small, with no words',
    component: 'HeatGrid',
    description: 'Catalogue 8: what was done each day, sixteen weeks of it, in the ink and in a hue.',
    height: 500,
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
    id: 'diff-words',
    title: 'Word by word',
    component: 'Diff',
    description: 'Catalogue 6: a text somebody corrected, in two sizes, and the fields of an object.',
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
    id: 'page-shortcuts',
    title: 'Keys',
    component: 'Page',
    description: 'Catalogue 6: j and k to move, Cmd or Ctrl with Enter to approve, and the same without a keyboard.',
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
  {
    id: 'remote-screen-zoom',
    title: 'Enlarged',
    component: 'RemoteScreen',
    description: 'Catalogue 6: a computer on a phone: enlarge it, go to where the agent pressed, see its pointer.',
    height: 520,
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

  // ── Messages of the Chat (catalogue 10) ───────────────────────────────────
  {
    id: 'message',
    title: 'Message',
    component: 'Message',
    description: 'What the Chat shows where a report was made: its cover, and a Band with its name and its buttons.',
  },
  {
    id: 'file-face',
    title: 'FileFace',
    component: 'FileFace',
    description:
      'The files of an order: a table as bars, a palette and the first words of a page, each read by the app.',
  },
  {
    id: 'file-view',
    title: 'FileView',
    component: 'FileView',
    description: 'The papers of an order, one at a time: the left and the right arrow go from one to the next.',
  },
  {
    id: 'mosaic',
    title: 'Mosaic',
    component: 'Mosaic',
    description: 'A wall of files: press one and it goes to the first place, press it there and it opens.',
  },
  {
    id: 'head',
    title: 'Head',
    component: 'Head',
    description: 'The first line of a message about an order: its number is a link, and one button follows it.',
  },
  {
    id: 'places',
    title: 'Places',
    component: 'Places',
    description: 'An order on its way: press another place, and it goes there.',
  },
  {
    id: 'crew',
    title: 'Crew',
    component: 'Crew',
    description: 'The checks of a release with their names, and the runs of a day over its hours.',
  },
  {
    id: 'band',
    title: 'Band',
    component: 'Band',
    description: "A summary in the worker's own colour, at the top of a page.",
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
    id: 'api-chat',
    title: 'iii.chat',
    topic: 'api',
    description: 'Catalogue 6: the Chat opened with a text to send, or at a conversation.',
  },
  {
    id: 'api-mic',
    title: 'iii.mic',
    topic: 'api',
    description: 'Catalogue 6: a note recorded at once, and sent when the worker says where.',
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
  {
    id: 'api-files',
    title: 'Files of the worker',
    topic: 'api',
    description: 'Catalogue 7: a file the worker has, copied, shared and saved without passing through the script.',
  },

  // ── Dashboards (src/lib/dashboards.ts) ────────────────────────────────────
  {
    id: 'dash-agents',
    title: 'Agent bill',
    topic: 'dashboard',
    description: 'What the agents spent today, by the hour and by model, and who is still at work.',
    height: 720,
    wide: true,
  },
  {
    id: 'dash-oncall',
    title: 'On call',
    topic: 'dashboard',
    description: 'What is broken takes the page; one button takes it and fixes it.',
    height: 720,
  },
  {
    id: 'dash-release',
    title: 'Release train',
    topic: 'dashboard',
    description: 'A sentence with a number to step, and the day it lands on a line.',
    height: 720,
  },
  {
    id: 'dash-support',
    title: 'Support desk',
    topic: 'dashboard',
    description: 'Who has waited longest, and an answer to send.',
    height: 720,
    wide: true,
  },
  {
    id: 'dash-coffee',
    title: 'Coffee shop',
    topic: 'dashboard',
    description: 'Today over last Tuesday, the hours of the week, and the beans that run out.',
    height: 720,
    wide: true,
  },
  {
    id: 'dash-deliveries',
    title: 'Deliveries',
    topic: 'dashboard',
    description: 'Three vans on their roads, and a stop that changes van.',
    height: 720,
  },
  {
    id: 'dash-cinema',
    title: 'Cinema tonight',
    topic: 'dashboard',
    description: 'Seats as squares to press.',
    height: 720,
  },
  {
    id: 'dash-station',
    title: 'Departures',
    topic: 'dashboard',
    description: 'The next trains, and the platforms they take for an hour.',
    height: 720,
    wide: true,
  },
  {
    id: 'dash-energy',
    title: 'Home energy',
    topic: 'dashboard',
    description: 'The sun over the house, and what is left for the car.',
    height: 720,
    wide: true,
  },
  {
    id: 'dash-garden',
    title: 'Plants',
    topic: 'dashboard',
    description: 'How wet each plant is, and when it wants water.',
    height: 720,
  },
  {
    id: 'dash-money',
    title: 'Money',
    topic: 'dashboard',
    description: 'What can be spent today, and why it is that number.',
    height: 720,
  },
  {
    id: 'dash-marathon',
    title: 'Marathon',
    topic: 'dashboard',
    description: 'Sixteen weeks of training, and the time they add up to.',
    height: 720,
  },
  {
    id: 'dash-sleep',
    title: 'Last night',
    topic: 'dashboard',
    description: 'A night on four lines, its score and the month behind it.',
    height: 720,
  },
  {
    id: 'dash-football',
    title: 'Match day',
    topic: 'dashboard',
    description: 'A match while it is played, a minute each second.',
    height: 720,
    wide: true,
  },
  {
    id: 'dash-beats',
    title: 'Beat box',
    topic: 'dashboard',
    description: 'Five sounds, sixteen steps each, and a head that goes round.',
    height: 720,
    wide: true,
  },
  {
    id: 'dash-studio',
    title: 'Podcast studio',
    topic: 'dashboard',
    description: 'An episode as a wave, its chapters and its cuts.',
    height: 720,
  },
  {
    id: 'dash-space',
    title: 'Launch pad',
    topic: 'dashboard',
    description: 'A count that holds, and a line that climbs.',
    height: 720,
  },
  // ── The playground's written runs (src/playground/runs.ts) ────────────────
  {
    id: 'play-bakery',
    title: 'A bakery’s morning',
    topic: 'playground',
    description: 'What runs out first, with the button that bakes more.',
    height: 720,
  },
  {
    id: 'play-tour',
    title: 'The band’s tour',
    topic: 'playground',
    description: 'A countdown, a road and a city at a time.',
    height: 720,
  },
  {
    id: 'play-aquarium',
    title: 'An aquarium',
    topic: 'playground',
    description: 'Two needles, a heater and who has eaten.',
    height: 720,
  },
  {
    id: 'play-chess',
    title: 'The chess club',
    topic: 'playground',
    description: 'A square per board, and the game on the one you pick.',
    height: 720,
  },
]

/** The examples of a component (its main one first). */
export function examplesOf(component: string): ExampleMeta[] {
  return EXAMPLES.filter((e) => e.component === component)
}

/** The examples of a topic. */
export function examplesFor(topic: 'composite' | 'api' | 'dashboard'): ExampleMeta[] {
  return EXAMPLES.filter((e) => e.topic === topic)
}
