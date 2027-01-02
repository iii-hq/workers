/**
 * The catalogue as the docs read it: the canonical catalog.json of @iii-dev/native-ui, each type's group,
 * slug and one-line description, which catalogue version added what, and the TSX view of props, events and
 * slots.
 */

import raw from '@iii-dev/native-ui/catalog.json'

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }

export interface PropSpec {
  tag: number
  name: string
  type: string
  enum?: string
  default: Json
  doc?: string
}

export interface SlotSpec {
  slot: number
  name: string
  many: boolean
  template?: boolean
}

export interface TypeSpec {
  tag: number
  name: string
  group: string
  consoleUi: string | null
  props: PropSpec[]
  events: string[]
  /** Handlers whose name isn't `on<Event>` here: `{ shortcut: 'onKey' }`. */
  handlers?: Record<string, string>
  slots: SlotSpec[]
}

export interface EventSpec {
  tag: number
  name: string
  args: string[]
  argsByType?: Record<string, string[]>
  doc?: string
}

export interface RequestSpec {
  method: number
  name: string
  args: Record<string, string>
  result: string
  doc?: string
}

export interface OpSpec {
  code: number
  name: string
  fields: [string, string][]
  doc?: string
}

export interface Catalog {
  catalogVersion: number
  doc: string
  encoding: { current: string; reserved: string[]; text: string; doc: string }
  features: string[]
  limits: Record<string, number>
  valueTypes: Record<string, string>
  binding: { doc: string; key: string }
  enums: Record<string, string[]>
  events: EventSpec[]
  commonProps: PropSpec[]
  reservedCommonPropTags: number[]
  firstTypePropTag: number
  types: TypeSpec[]
  icons: { doc: string; names: string[] }
  remoteScreen: Record<string, Json>
  protocol: {
    vmToHost: OpSpec[]
    hostToVm: OpSpec[]
    requests: RequestSpec[]
    errorCodes: string[]
    errorDoc?: string
    env: Record<string, Json>
    rootPage: string
  }
}

export const catalog = raw as unknown as Catalog

/** `ListDetail` → `list-detail`. */
export function slugOf(name: string): string {
  return name.replace(/([a-z0-9])([A-Z])/g, '$1-$2').toLowerCase()
}

export const typesBySlug = new Map(catalog.types.map((t) => [slugOf(t.name), t]))

/** The catalogue version that added a type, or a `Type.prop` / `Type.onEvent` of an older type (the SDK's SINCE). */
export const SINCE: Readonly<Record<string, number>> = {
  Markdown: 2,
  Lanes: 2,
  'Icon.hue': 2,
  'Badge.hue': 2,
  'StatusDot.hue': 2,
  'Chip.hue': 2,
  'List.dragGroup': 2,
  'List.onDrop': 2,
  'ListDetail.listFill': 2,
  Checkbox: 3,
  Avatar: 3,
  Timestamp: 3,
  CodeView: 3,
  Stat: 3,
  Chart: 3,
  Gauge: 3,
  Meter: 3,
  Steps: 3,
  Waveform: 3,
  'Card.tone': 3,
  'List.anchor': 3,
  'List.onStartReached': 3,
  Widget: 4,
  'List.fit': 4,
  'Stat.chart': 4,
  'Chart.curve': 4,
  Slider: 5,
  TimePicker: 5,
  Sentence: 5,
  DataGrid: 5,
  Countdown: 5,
  Timeline: 5,
  Dial: 5,
  HeatGrid: 5,
  ValueView: 5,
  Diff: 5,
  Treemap: 5,
  Flow: 5,
  'Divider.now': 5,
  'Divider.zone': 5,
  'ListRow.time': 5,
  'ListRow.hue': 5,
  'ListRow.depth': 5,
  'ListRow.expandable': 5,
  'ListRow.expanded': 5,
  'ListRow.zone': 5,
  'ListRow.timeTone': 5,
  'Stat.control': 5,
  'Stat.footer': 5,
  'Chart.tones': 5,
  'Chart.selected': 5,
  'Chart.stack': 5,
  'Chart.live': 5,
  'Meter.selected': 5,
  'Meter.onSelect': 5,
  Video: 6,
  HtmlView: 6,
  'Image.file': 6,
  'Image.aspect': 6,
  'Image.region': 6,
  'Image.point': 6,
  'Image.zoom': 6,
  'Image.anchor': 6,
  'Image.onPress': 6,
  'Image.onRegion': 6,
  'Image.onError': 6,
  'RemoteScreen.zoom': 6,
  'RemoteScreen.region': 6,
  'RemoteScreen.point': 6,
  'RemoteScreen.onRegion': 6,
  'Scroll.snap': 6,
  'Scroll.at': 6,
  'Scroll.onSelect': 6,
  'Markdown.images': 6,
  'Markdown.onOpen': 6,
  'Text.size': 6,
  'TextField.role': 6,
  'ListRow.subtitleTone': 6,
  'ListRow.titleLines': 6,
  'CodeView.numbers': 6,
  'Timestamp.size': 6,
  'DataGrid.checked': 6,
  'DataGrid.onCheck': 6,
  'Diff.role': 6,
  'Chart.ahead': 6,
  'Chart.zeros': 6,
  'Meter.tones': 6,
  'Timeline.nowLabel': 6,
  'Waveform.source': 6,
  'Button.onHold': 6,
  'Button.keys': 6,
  'IconButton.onHold': 6,
  'Page.shortcuts': 6,
  'Page.onShortcut': 6,
  Canvas: 7,
  Compare: 7,
  Blocks: 7,
  Pin: 7,
  'HtmlView.page': 7,
  'HtmlView.resize': 7,
  'HtmlView.fold': 7,
  'HtmlView.cover': 7,
  'HtmlView.onFrame': 7,
  'HtmlView.onEnd': 7,
  Ring: 8,
  Road: 8,
  Tiles: 8,
  Spine: 8,
  'Blocks.hue': 8,
  'Blocks.selected': 8,
  'Blocks.side': 8,
  'Blocks.onSelect': 8,
  'Meter.states': 8,
  'Timeline.months': 8,
  'Chart.cone': 8,
  'Chart.marks': 8,
  'Chart.endLabels': 8,
  'Chart.yLabels': 8,
  'Chart.ticks': 8,
  'Chart.highlight': 8,
  'Chart.values': 8,
  'HeatGrid.cell': 8,
  'HeatGrid.ink': 8,
  'Lanes.marks': 8,
  'Lanes.folded': 8,
  'Pin.size': 8,
  'Sentence.onChange': 8,
  'Image.mark': 9,
  'RemoteScreen.foot': 9,
  'RemoteScreen.mark': 9,
  'RemoteScreen.onDrag': 9,
  Band: 10,
  Crew: 10,
  Head: 10,
  Message: 10,
  Places: 10,
  'Band.ground': 12,
  FileFace: 12,
  FileView: 12,
  Mosaic: 12,
  'Page.titleEnd': 12,
  MessageField: 13,
  'Text.fontWeight': 13,
  'Badge.solid': 13,
  'Avatar.solid': 13,
  'Chip.count': 13,
  'Markdown.size': 13,
  'Markdown.names': 13,
  'ListRow.compact': 13,
  'ListRow.titleWeight': 13,
  'Card.kind': 13,
  'Card.flush': 13,
  'ListDetail.listWidth': 13,
  'Page.onPress': 13,
  'Box.above': 13,
  'Box.hover': 13,
  'Box.onDismiss': 13,
  'Band.fill': 13,
}

export function sinceOf(key: string): number {
  return SINCE[key] ?? 1
}

/** What each catalogue version added. */
export const CATALOG_VERSIONS: { version: number; title: string; added: string }[] = [
  {
    version: 1,
    title: 'The base catalogue',
    added:
      'Layout (Column, Row, Box, Scroll, Spacer, Divider), content (Text, Icon, Badge, StatusDot, Spinner, Progress, EmptyState, Image, StatusPanel), inputs (Button, IconButton, TextField, Switch, Segmented, Chip), collections (the templated List, ListRow, Card), the page chrome (Page, ListDetail, Sheet) and RemoteScreen.',
  },
  {
    version: 2,
    title: 'Boards and documents',
    added:
      'Markdown, Lanes, drag and drop between Lists (List.dragGroup and onDrop), the named hue on Icon, Badge, StatusDot and Chip, and ListDetail.listFill.',
  },
  {
    version: 3,
    title: 'Dashboards, people, code and progress',
    added:
      'Checkbox, Avatar, Timestamp, CodeView, Stat, Chart, Gauge, Meter, Steps and Waveform; Card.tone; List.anchor and onStartReached; a toast with an action; the icon list every host bundles.',
  },
  {
    version: 4,
    title: 'Home widgets and the chart style',
    added:
      "Widget and List.fit, with the protocol feature widget.v1: an app declares widgets (defineApp({ widgets })) that the iii app's Home shows in S, M, L and XL cells, each with a parameter form whose parameters can follow another's value (when) and the widget's size (sizes). Stat.chart (backdrop: the series fills the Stat below its text) and Chart.curve (smooth by default, or straight); every area fades from its line down to the plot's bottom. Seven icons for machine metrics: arrow-down-up, ethernet-port, fan, gpu, memory-stick, microchip, thermometer.",
  },
  {
    version: 5,
    title: 'Time and data',
    added:
      "Slider, TimePicker and Sentence; DataGrid; Countdown, Timeline, Dial and HeatGrid, which the host keeps in time with its own clock; ValueView and Diff, any JSON value read, edited and compared; Treemap and Flow. Chart bars with a tone each, a selected bar, an opposed stack and live buckets; Stat's control and footer slots; ListRow's time, hue, depth and expandable rows; Divider's now; a Meter segment to tap. The events end, commit, edit, sort, filter and open; the value type (a JSON value in a box of one, so null and not set differ); env.timeZone, env.width and env.height. The web preview here draws a Timeline, a HeatGrid, a Sentence, a ListRow and a Meter with all of it: the pages of the other pieces show their source, and the iii app draws them.",
  },
  {
    version: 6,
    title: 'Media, gestures, the Chat and the microphone',
    added:
      "Video and HtmlView; files the worker has, fetched by the app part by part and never by the script (Image.file, Video, HtmlView, a Markdown's pictures). Image and RemoteScreen show a region, a pointer and a zoom, and an Image says where it was pressed; Markdown draws the pictures it is given; a Scroll stops at a child (snap, at); a DataGrid's rows are marked (checked); a Diff by words; a Chart's bars ahead; a Waveform of the recording that runs; a ListRow's subtitle in a tone, a CodeView's own line numbers, a Timeline's muted track, an elapsed Timestamp of any size. A Text of any size, a TextField in a role with no box, a ListRow's title of up to three lines, an Image cut from its top, a value, a cell, a Meter's segment and a track's detail in a tone, a Chart's zeros, a step's end, the words of a Timeline's now, a Button's key. Buttons held (onHold), a Page's shortcuts for a keyboard, iii.chat and iii.mic, and iii.nav.push from a widget. The events hold, shortcut, region, check and time. Ten icons: arrow-down-to-line, audio-lines, book-open, chart-no-axes-column-increasing, folder-x, message-circle-question-mark, message-square-plus, mic, pen-line, wrench.",
  },
  {
    version: 7,
    title: 'A surface of boards, before and after, a page at its own width',
    added:
      "Canvas, a surface with pictures at their places that the person moves and enlarges: titles, labels, a note's pins, a bar by the selected board, a small map, the cursor of who works on it, and a board's live page in its place. Compare (before and after), Blocks (done, being done, to come) and Pin (a note's number in a list). An HtmlView laid out at a width of its own (page), which the person changes with a handle (resize), with the events frame and end, a cover and a foldable's shadow. iii.clipboard.writeFile, and a file of the worker's in iii.share and iii.saveFile; env.hinge, where the screen bends.",
  },
  {
    version: 8,
    title: 'What is made of parts, and when it lands',
    added:
      "Ring (how far it is, with an arc for each of its pieces), Road (now, the day it is due, the day it lands), Tiles (a page whose tiles arrange themselves by its width) and Spine (what comes next, down a phone's page). Four states that look the same everywhere, done, in review, in progress and to do, in one hue: Blocks with a hue, ids to pick, squares, one that asks and one somebody is on; Meter.states. A Timeline's tracks with spans, capsules or blocks, with the day they are due and the day they land, on as many lines as they need, and the months over the days. A Chart's way ahead on a line, with a cone, marks, end labels and ticks; bars with highlight and values. A small HeatGrid (cell, ink), a Sentence with a number to step, marks and folded lanes in a Lanes, a Pin of any size.",
  },
  {
    version: 9,
    title: 'A live screen under a bar, in a grid and beside a conversation',
    added:
      'RemoteScreen: a foot for a bar of the app, under which the page goes on with its colours, and onDrag, which way a finger scrolls it; mark, an outline around a part of the picture with the rest dimmed, on an Image too. iii.chat.open with a text for the field, and iii.env.catalog, the catalogue the app draws, for an app that also runs on older ones. A RemoteScreen scrolled out of sight stops by itself.',
  },
  {
    version: 10,
    title: 'Messages of the Chat',
    added:
      "defineMessage: what the iii app draws in a conversation where one of the worker's functions ran, whoever ran it, in place of the row of the call. One message for each answer, live while it is on screen, its words where it can't be drawn. Band, a Column in the worker's own colour with its ink, and iii.openUrl for an address of the worker's own (iii://<ns>/…), without a question. Head, a message's first line; Places, one thing in the place it is in, out of a few; Crew, an i for each thing that is done, going on or to come.",
  },
  {
    version: 11,
    title: 'The person’s own photos and files',
    added:
      'iii.files.pick: the person chooses photos, videos and files in the system’s own way, a phone’s camera included, and the script hears their names, types and sizes, why one can’t be taken, and a small picture of each photo. sendTo has the app send one to a function of the worker in pieces, with its progress, and goes on by itself when the connection comes back. The script never gets the bytes. The error code unreadable.',
  },
  {
    version: 12,
    title: 'What files look like, one of them whole, and a wall of them',
    added:
      'FileFace, what a file looks like, small: its picture, its first page, the bars of a table, a palette, the wave of a sound, its first words. The app reads it and draws it. FileView, one file, whole, in the app’s own viewer: a PDF, a text, a table, JSON, Markdown, what is in a ZIP. Mosaic, pieces of different sizes that touch, placed by the app from a rule: one item more is one item sent, and new ones wait while the person is further down. Band.ground, black in both themes, for words over a picture. Page.titleEnd, a place right after the title.',
  },
  {
    version: 13,
    title: 'Where a message is written',
    added:
      'MessageField, a text that grows with its words, in which marks, names and code look as they will once it is sent: the script gives the looks, hears the caret and the keys it asked for, writes over a part of the text, and takes files that are pasted or dropped. For a conversation around it: Text.fontWeight, and Text.size from 10 on; Badge.solid and Avatar.solid, a whole hue; Chip.count; Markdown.size and Markdown.names; ListRow.compact on a wide window and titleWeight; Card.kind, quiet, raised or plain, and Card.flush for a picture from edge to edge; a List with anchor bottom whose few items stand at its bottom; ListDetail.listWidth; a line between the groups of an action menu; Page.onPress, a press on its title; Box.above, a layer over the page on top of a Box, which goes with onDismiss, and Box.hover, buttons while a pointer is over it; Band.fill, a colour of your own with its ink. drawsCatalog(n) asks what the app draws, also before its turn. Five icons: folder-search, message-square-quote, message-square-text, smile, square-pen.',
  },
]

/** The newest catalogue the web preview runs (@iii-dev/native-ui-web). */
export const WEB_CATALOG = 13

/** The types it has no drawing of: each has its source and its reference here, and no live preview. */
export const WEB_MISSING = [
  'Band',
  'Crew',
  'DataGrid',
  'Dial',
  'Diff',
  'FileFace',
  'FileView',
  'Flow',
  'Head',
  'Message',
  'Mosaic',
  'Places',
  'TimePicker',
  'Treemap',
  'ValueView',
  'Video',
]

/** Whether the web preview draws this type (a catalogue type's name). */
export function webDraws(type: string): boolean {
  return !WEB_MISSING.includes(type)
}

/** The docs' groups, in the order the navigation shows them. */
export const GROUPS: { id: string; title: string; types: string[] }[] = [
  { id: 'layout', title: 'Layout', types: ['Column', 'Row', 'Box', 'Scroll', 'Tiles', 'Spacer', 'Divider'] },
  {
    id: 'content',
    title: 'Content',
    types: [
      'Text',
      'Icon',
      'Badge',
      'StatusDot',
      'Spinner',
      'Progress',
      'EmptyState',
      'Image',
      'StatusPanel',
      'Markdown',
    ],
  },
  { id: 'media', title: 'Media', types: ['Video', 'HtmlView', 'FileFace', 'FileView'] },
  { id: 'canvas', title: 'The canvas', types: ['Canvas', 'Compare'] },
  { id: 'people', title: 'People, time and code', types: ['Avatar', 'Timestamp', 'CodeView'] },
  {
    id: 'input',
    title: 'Inputs',
    types: [
      'Button',
      'IconButton',
      'TextField',
      'MessageField',
      'Switch',
      'Segmented',
      'Chip',
      'Checkbox',
      'Slider',
      'TimePicker',
      'Sentence',
    ],
  },
  { id: 'collection', title: 'Collections', types: ['List', 'ListRow', 'Card', 'Lanes', 'Mosaic', 'DataGrid'] },
  {
    id: 'data',
    title: 'Data',
    types: ['Stat', 'Chart', 'Gauge', 'Meter', 'Steps', 'Waveform', 'Treemap', 'Flow'],
  },
  { id: 'parts', title: 'What is made of parts', types: ['Ring', 'Road', 'Blocks', 'Pin'] },
  { id: 'time', title: 'Time', types: ['Countdown', 'Timeline', 'Spine', 'Dial', 'HeatGrid'] },
  { id: 'values', title: 'Values', types: ['ValueView', 'Diff'] },
  { id: 'chrome', title: 'Pages and overlays', types: ['Page', 'ListDetail', 'Sheet', 'RemoteScreen'] },
  { id: 'widgets', title: 'Home widgets', types: ['Widget'] },
  { id: 'messages', title: 'Messages of the Chat', types: ['Message', 'Head', 'Band', 'Places', 'Crew'] },
]

export function groupOf(type: string): { id: string; title: string } {
  const g = GROUPS.find((x) => x.types.includes(type))
  return g ? { id: g.id, title: g.title } : { id: 'other', title: 'Other' }
}

/** One sentence per type: what it is for. */
export const SUMMARY: Record<string, string> = {
  Column: 'Lays its children out top to bottom, with a gap, a cross-axis alignment and a main-axis arrangement.',
  Row: 'Lays its children out side by side; a child with a weight takes the space left, and a Row can wrap.',
  Box: 'Stacks its children on top of each other, aligned to one of nine places: a badge over a corner, a label over an image.',
  Scroll:
    'A scrolling column (or row) for content of a modest size, with pull to refresh. Long data belongs in a List.',
  Spacer: 'Empty space of a fixed size, or with a weight, the space left in a Row or a Column.',
  Divider: 'A hairline between blocks, horizontal or vertical, with an optional inset.',
  Text: "Text in one of the app's type roles and tones, with a line limit, an overflow style, an alignment and taps.",
  Icon: "An icon from the catalogue's list, in a tone or a named hue.",
  Badge: 'A small pill: a state, a count or a label, in a variant or a named hue, with an optional icon.',
  StatusDot: 'A dot that says how something is: idle, ok, warning, alert or accent, steady or pulsing.',
  Spinner: 'An indeterminate spinner for work in progress, in a tone.',
  Progress: 'A thin bar for progress: a fraction from 0 to 1, or indeterminate.',
  EmptyState: 'What a screen shows when it has nothing yet: an icon in a tile, a title, a line and actions.',
  Image:
    'A picture from a data URI or a file the worker has, whole or a part of it, with a pointer on it, that the person can enlarge. No URLs.',
  StatusPanel:
    'A tinted panel for a notice: info, success, a warning or an alert, with a headline, a detail and an action.',
  Markdown: 'CommonMark and GFM drawn by the host, never raw HTML; a tapped link is an event, not a navigation.',
  Avatar: 'A person or an agent: an image, an icon or initials in a hue from the name, with a status dot.',
  Timestamp:
    "A time drawn by the host in the person's locale and kept current: relative, short, elapsed, a date or a time.",
  CodeView: "Code in the app's editor colours, with line numbers, marked lines, wrapping, diffs and line taps.",
  Button: 'A button in one of six kinds, with an icon, a trailing icon, a small size and a loading state.',
  IconButton: 'A square button with one icon and a label for screen readers, in a tone, optionally active.',
  TextField:
    'A text input whose text belongs to the host: edits arrive as onChange, writes land per the text handshake.',
  MessageField:
    'Where a message is written: a text that grows with its words and shows its marks and names as they will look, with files pasted or dropped on it.',
  Switch: 'An on/off toggle, with an optional label that toggles too; the change shows at once.',
  Segmented: 'A row of exclusive options, with optional icons; the choice shows at once.',
  Chip: 'A compact pill for filters and choices: selected or not, in a tone or a hue.',
  Checkbox: 'A box that is checked, unchecked or mixed, with a label that toggles too and a struck-through done state.',
  List: 'A virtualized list whose items live on the host: up to four templates bound to item fields, with paging, refresh, a bottom anchor and drag and drop.',
  ListRow: "The app's list row: an icon or a leading slot, a title, a subtitle, trailing content and a chevron.",
  Card: "The app's relief card: a column of children on a raised surface, selectable, pressable, with a tone.",
  Mosaic:
    'Pieces of different sizes that touch, as many as a List holds: the app places them from a rule, moves them and finds the next one an arrow takes.',
  FileFace:
    'What a file looks like, small: its picture, its first page, a table as bars, a palette, the wave of a sound, its first words. The app reads it.',
  FileView:
    'One file, whole, in the app’s own viewer: a PDF, a text, a table, JSON, Markdown, what is in a ZIP. The script says which file it is.',
  Lanes:
    'Lanes side by side when they fit (a board), some of them folded to a strip, else one per page under tabs; the host decides from its width.',
  Stat: 'A metric tile: a label, a value with its unit, a delta, a detail and a sparkline, under the text or behind it.',
  Chart: 'A line, area or bar chart of one or more series, with axes, thresholds, a legend and a readout.',
  Gauge: 'A value out of a range as a ring or a half ring, turning warning and danger at its thresholds.',
  Meter:
    'A bar split into segments that add up to a whole (disk use, a budget, what is done of a thing), with a legend.',
  Steps: 'The steps of a process, each pending, active, done, blocked, failed or skipped, down a rail or across.',
  Waveform: 'An audio waveform from peaks, with the part played, markers and a playhead to scrub.',
  Page: 'A page of the app: the top bar with its title, back or close, actions, and the top, body and bottom slots.',
  ListDetail: 'A list and its detail: side by side on a wide window, the detail over the list on a phone.',
  Sheet: 'A bottom sheet over the page while it is open, with a title; closing it is an event.',
  RemoteScreen:
    "A remote browser's screen streamed from the engine, with taps and keys going back. The web preview draws a placeholder.",
  Band: "A Column in the worker's own colour, with the ink that goes on it: the foot of a message, where its name and its buttons are.",
  Head: "A message's first line: the worker's glyph, a title, what the thing is called there, as a link, and one small control.",
  Places:
    "One thing in the place it is in, out of a few, as a ticket in its column: what stands there is on a sheet of the worker's colour, and it goes when its place changes.",
  Crew: 'An i for each thing, done, going on or to come: the checks of a pull request with their names, or the runs of a day over its hours.',
  Message:
    "The root of what a worker draws in the Chat where one of its functions ran. defineMessage makes it around the view; an app doesn't write it.",
  Widget:
    "A Home widget's root: the frame, the header (icon, title, subtitle, a badge in a tone) and a tap that opens a page; the body fills the cell and never scrolls.",
  Slider:
    'A number picked on a track, with steps, marks and a label: change follows the finger, commit comes once when it lets go.',
  TimePicker:
    "The platform's own time, date or date-and-time picker, open in the page; the value is a wall-clock string, with no zone.",
  Sentence:
    'A rule or a schedule in words, with gaps to tap: the script opens an editor under the gap, or its number goes up and down in place.',
  DataGrid:
    'A table of many rows from a list on the host: a header that sorts, column summaries that filter, and cards in a compact window.',
  Countdown:
    "The time left until a moment, counted by the host's clock: digits, a ring, words or a bar, and one end event at zero.",
  Timeline:
    'Lanes of marks over hours or days, or of spans of work with what is done of them, with a line for now that moves by itself.',
  Dial: 'A day on a 24-hour face, with marks at their minutes and a hand that turns to pick a time.',
  HeatGrid: 'Named rows by named columns, a colour per cell (a level, dots of hues, a tone): what starts when.',
  ValueView:
    'Any JSON value as a form: objects and lists open in place, scalars edited in their own type, changes against a base marked.',
  Diff: 'What changed between two JSON values, found by the host: a line per change, a block of removed and added lines, or a text word by word.',
  Treemap: 'An area split into tiles as large as their share, stronger by heat; a second tap goes inside.',
  Flow: 'Two or three columns of nodes joined by ribbons as wide as their value: who writes, where, who listens.',
  Video:
    'A recording the worker has, played in the page: a still to tap, a bar with marks at the moments worth going to.',
  HtmlView:
    'A page of HTML somebody published, with its own script, in a sealed box: it opens no connection, keeps nothing and sees nothing of the app.',
  Canvas:
    'A surface with pictures at their places, that the person moves and enlarges: titles, notes, a bar by the selected board, and its live page.',
  Compare:
    'Before and after of one picture: cut at a line to drag, side by side, or the before while it is held; on a foldable, a page each.',
  Blocks: 'A block for each thing, done, in review, being done or to come: in a line, as tiles or as squares to pick.',
  Pin: "A number in a ring, a note's or a milestone's: not sent, waiting, being done or done.",
  Ring: 'How far something made of parts is: the whole inside, an arc for each of its pieces outside, a number in the middle.',
  Road: 'Where one thing is between its start and its end: a line up to now, the day it is due and the day it lands.',
  Tiles:
    'A page of a few things of different sizes that arranges itself by its own width: side by side on a computer, two by two on a phone.',
  Spine:
    'A line of time down the page: a date and a mark at the start, and beside them a card, a line of text, whatever it is.',
}

/** The JSX children that become a type's text. */
export const CHILDREN_AS_TEXT: Record<string, string> = {
  Text: 'text',
  Button: 'text',
  Badge: 'text',
  Chip: 'text',
  Markdown: 'text',
  Checkbox: 'text',
  CodeView: 'code',
}

/** A prop's type as TSX takes it. */
export function tsType(p: PropSpec, owner?: string): string {
  switch (p.type) {
    case 'bool':
      return 'boolean'
    case 'int':
    case 'float':
    case 'dp':
      return 'number'
    case 'string':
      return 'string'
    case 'strings':
      return 'string[]'
    case 'icon':
      return 'IconName'
    case 'textWrite':
      return owner === 'MessageField' ? 'string | { text, caret? }' : 'string'
    case 'lookWrite':
      return '{ from, to, as }[]'
    case 'padding':
      return 'number | [v, h] | [top, end, bottom, start]'
    case 'enum':
      return (catalog.enums[p.enum ?? ''] ?? []).map((v) => `'${v}'`).join(' | ')
    case 'json':
      return 'JSON'
    case 'value':
      return 'JSON | undefined'
    default:
      return p.type
  }
}

/** A prop's default as TSX would write it. */
export function tsDefault(p: PropSpec): string {
  const d = p.default
  if (d === null || d === undefined) return '—'
  if (p.type === 'enum' && typeof d === 'number') return `'${catalog.enums[p.enum ?? '']?.[d] ?? d}'`
  if (p.type === 'textWrite') return "''"
  return JSON.stringify(d)
}

export function eventSpec(name: string): EventSpec | undefined {
  return catalog.events.find((e) => e.name === name)
}

/** `press` → `onPress`, or the name the type gives it. */
export function handlerName(event: string, type?: TypeSpec): string {
  return type?.handlers?.[event] ?? `on${event[0].toUpperCase()}${event.slice(1)}`
}

/** An event's arguments for a type (`select` is `[line]` on a CodeView). */
export function eventArgs(type: string, event: string): string[] {
  const e = eventSpec(event)
  return e?.argsByType?.[type] ?? e?.args ?? []
}

/** The TSX prop of a slot: slot 0 is `children` (its own name works too). */
export function slotProp(slot: SlotSpec): string {
  return slot.slot === 0 ? 'children' : slot.name
}
