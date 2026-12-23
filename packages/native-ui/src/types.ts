/** Types shared by the SDK's modules and the generated props. */

import type {
  BlockState,
  BoardState,
  Hue,
  KnownIcon,
  LabelPlace,
  MarkState,
  PinState,
  SortDir,
  StepState,
  SummaryKind,
  TextRole,
  Tone,
  ValueKind,
} from './generated/catalog'

export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue }
export type JsonObject = { [key: string]: JsonValue }
export type Unsubscribe = () => void

/**
 * A Lucide icon name in kebab-case (`globe`, `refresh-cw`): one of the
 * catalogue's `icons` (offered by the editor), or any string, which a host
 * without that icon draws as a neutral square.
 */
export type IconName = KnownIcon | (string & {})

/** A Chart's series: one array of numbers, or one array per series; null is a gap. */
export type ChartSeries = readonly (number | null)[] | readonly (readonly (number | null)[])[]

/** A dashed horizontal line of a Chart. */
export interface ChartThreshold {
  value: number
  /** Default muted. */
  tone?: Tone
  label?: string
}

/** One step of a Steps. */
export interface StepItem {
  title: string
  detail?: string
  /** Default pending. */
  state?: StepState
  /** 0..1: a thin bar under an active step. */
  progress?: number
  /** Catalogue 6: a few words at the end of the title's line (`14:22`), in the vertical form that isn't compact. */
  end?: string
}

/**
 * A bar's tone instead of its hue (Chart `tones`): one per point when the
 * series is a `number[]`; one entry per series when it is a `number[][]`,
 * a tone for all its bars or an array with one per point.
 */
export type ChartTones = readonly (Tone | null | readonly (Tone | null)[])[]

/** When a live Chart's last point began (epoch ms) and how long each lasts (ms): the host moves the bars on by itself. */
export interface ChartLive {
  at: number
  every: number
}

/** A part of a Sentence: words, or a gap the person fills. */
export type SentencePart = string | SentenceSlot

export interface SentenceSlot {
  id: string
  /** What fills it now (`weekdays`, `09:00`); '' shows …. */
  text: string
  /** What it is for, to a screen reader (`days`). */
  label?: string
}

/** A run on a Timeline, done or to come: the host draws it solid or hollow by its clock. */
export interface TimelineMark {
  /** Epoch ms. */
  at: number
  /** How long, ms; missing = 0 (the smallest mark). */
  for?: number
  /** What `onSelect` gives; a mark without one selects its track only. */
  id?: string
  /** Default ok. */
  state?: MarkState
}

/** A lane of a Timeline. */
export interface TimelineTrack {
  id: string
  label: string
  detail?: string
  /** Catalogue 6: the detail's colour, for the lane that asks for attention. */
  detailTone?: Tone
  /** Its dot and marks; missing = the text's color. */
  hue?: Hue
  marks: readonly TimelineMark[]
  /** A schedule too frequent to draw each start: a stripe, under the marks. */
  band?: { every: number; from?: number; to?: number }
  /** A few words in the lane when nothing is in view (`Next Mon 08:00`). */
  note?: string
  /**
   * Catalogue 6: all of it in the muted ink, whatever its hue: something silenced or switched off. Say so in `detail`
   * too, as a screen reader doesn't.
   */
  muted?: boolean
}

/** A stretch marked down every lane of a Timeline (two starts together). */
export interface TimelineHighlight {
  at: number
  for: number
  tone?: Tone
  label?: string
}

/** A dot on a Dial. */
export interface DialMark {
  id: string
  /** Minutes from midnight, 0..1439. */
  minute: number
  hue?: Hue
  /** Default ok. */
  state?: MarkState
  label?: string
}

/** What a cell of a HeatGrid holds; a cell not named is empty. */
export interface HeatCell {
  r: number
  c: number
  /** A dot each; past 4, three and a plus. */
  dots?: readonly Hue[]
  /** 0..1: how full of the grid's hue. */
  level?: number
  /** A border and a faint fill. */
  tone?: Tone
  /** What a screen reader says (`Mon 09:00, 2 schedules`). */
  label?: string
  /** Drawn faint (hours gone by). */
  dim?: boolean
}

/**
 * A place in a JSON value: object keys and list indexes, outermost first.
 * `['customer', 'name']`, `['items', 0, 'qty']`; `[]` is the value itself.
 * `valueAt` and `withValueAt` read and write one.
 */
export type ValuePath = readonly (string | number)[]

/**
 * What ValueView and Diff show: any JSON. `null` is the JSON null here, not
 * the default; `undefined` is not set.
 */
export type ValueProp = JsonValue | Binding | undefined

/** A choice: the value alone, or with a label and a color. */
export type ValueOption = string | number | boolean | { value: string | number | boolean; label?: string; hue?: Hue }

/** What the JSON alone does not say about the value at `path` (ValueView `hints`). */
export interface ValueHint {
  /** null as a step = every item of a list: `['items', null, 'price']`. */
  path: readonly (string | number | null)[]
  kind?: ValueKind
  options?: readonly ValueOption[]
  decimals?: number
  /** Instead of the kind in words at the row's end (`one of 4`). */
  note?: string
  /**
   * Catalogue 6: the value's colour while it is read, not while it is edited. Never the colour alone: `note`, or the
   * words around it, say what is wrong.
   */
  tone?: Tone
}

/** The order the rows of a DataGrid are in. */
export interface GridSort {
  id: string
  /** Default asc. */
  dir?: SortDir
}

/** A bar of a column's summary: how many rows hold what. */
export interface GridSummaryPart {
  /** Its size. */
  value: number
  label: string
  hue?: Hue
  /** What `onFilter` gives; missing = the label. */
  filter?: JsonValue
}

/** Under a DataGrid column's title: how its values are spread. */
export interface GridSummary {
  kind: SummaryKind
  parts?: readonly GridSummaryPart[]
  hue?: Hue
  /** The index of the part in force as a filter. */
  selected?: number | null
  /** For `text` (`187 different`). */
  text?: string
}

/** A tile of a Treemap. */
export interface TreemapItem {
  id: string
  label: string
  detail?: string
  /** Its size; 0 or less draws no tile. */
  value: number
  /** 0..1, how strong its color; missing = 0.5. */
  heat?: number
  hue?: Hue
}

/** A node of a Flow. */
export interface FlowNode {
  id: string
  label: string
  detail?: string
}

/** A ribbon of a Flow, from a node to one of the next column. */
export interface FlowLink {
  from: string
  to: string
  value: number
  hue?: Hue
}

/**
 * Bytes the worker has, fetched by the app and never by the script
 * (catalogue 6): the app calls `fn`, a function of the app's own namespace,
 * with `payload` and `{offset, length}`, and reads `{data, size, mime}`,
 * `data` in base64.
 */
export interface HostFile {
  fn: string
  payload?: JsonObject
  /**
   * A hash or a commit: the same `fn`, `payload` and `key` are the same bytes
   * for ever, so the app keeps them on the device (7 days at most) and
   * doesn't ask again. None for a picture that shows private things: without
   * one nothing is kept.
   */
  key?: string
}

/** A part of a picture, in fractions 0..1 of the whole, from its top left (catalogue 6). `regionAround` makes one. */
export type PictureRegion = readonly [x: number, y: number, w: number, h: number]

/** A pointer on a picture, in fractions 0..1 of the whole (catalogue 6). */
export interface PicturePoint {
  x: number
  y: number
  /** The ring's; default attention. */
  tone?: Tone
  /** Instead of the tone. */
  hue?: Hue
}

/** A picture of a Markdown text (catalogue 6): one of `src` and `file`; with neither it is still loading. */
export interface MarkdownImage {
  /** A data URI, as Image's `src`. */
  src?: string
  file?: HostFile
  /** Its size in px, for its shape before it is there. */
  w?: number
  h?: number
  /** Instead of the text's own. */
  alt?: string
  /** A video's still: a play mark over it. */
  play?: boolean
}

/** The pictures of a Markdown text by their address as written in it. */
export type MarkdownImages = { readonly [address: string]: MarkdownImage }

/** A moment of a Video worth going to (catalogue 6). */
export interface VideoMark {
  /** Seconds. */
  at: number
  label?: string
  /** Default the text's color. */
  tone?: Tone
}

/**
 * Keys that do something in a Page (catalogue 6): `j`, `shift+j`, `mod+enter`
 * (`mod`: Cmd on Apple, Ctrl elsewhere). A press counts once: a key held down
 * doesn't repeat it, but for the bare arrows, which move.
 */
export interface PageShortcut {
  id: string
  keys: string
  /** What it does, for the app's command palette. */
  label: string
}

/** A board's picture at one width (catalogue 7): a file, and how many px wide it is. */
export interface BoardFile extends HostFile {
  w: number
}

/** A picture at its place on a Canvas (catalogue 7), in units: dp at zoom 1. */
export interface Board {
  id: string
  x: number
  y: number
  w: number
  h: number
  /** Over it, on one line. */
  title?: string
  /** A small play sign before the title: its page can play. */
  playable?: boolean
  /** The same picture at several widths; the app fetches the one it needs. None: a plain block. */
  files?: readonly BoardFile[]
  /** Default ready. */
  state?: BoardState
  /** At a quarter of its ink. */
  dim?: boolean
  /** Its corners, in units; default 24, and never more than 10 dp on the screen. */
  radius?: number
  /** What a screen reader says; missing = the title. */
  a11y?: string
}

/** Words at a place of a Canvas (catalogue 7), at their own size on the screen whatever the zoom. */
export interface CanvasLabel {
  id: string
  x: number
  y: number
  text: string
  detail?: string
  /** Default heading above, strong below. */
  role?: TextRole
  /** A dot before the text. */
  hue?: Hue
  /** Over y (above, the default) or under it. */
  place?: LabelPlace
  /** Not drawn under this zoom. */
  minZoom?: number
}

/** What a note's number looks like, on a Canvas and on a Compare (catalogue 7). */
export interface PinLook {
  /** 1 to 999. */
  n?: number
  /** Default draft. */
  state?: PinState
  hue?: Hue
  /** The one being written or read: larger. */
  active?: boolean
}

/** A note's number at a place of a board (catalogue 7): x and y in fractions of it. */
export interface CanvasPin extends PinLook {
  id: string
  board: string
  x: number
  y: number
  /** What a screen reader says; missing = the number and the state in words. */
  a11y?: string
}

/** A note's number on one of the two pictures of a Compare (catalogue 7), in fractions of it. */
export interface ComparePin extends PinLook {
  x: number
  y: number
  /** Default before. */
  side?: 'before' | 'after'
}

/**
 * Where a Canvas goes (catalogue 7): to all of it, to some boards, to a part
 * of the world (units), or a step larger or smaller where it is. `pad`: dp
 * left free around, default 24. It asks each time its signal is set, with
 * the same place too: make the object anew (`setView({ all: true })`).
 */
export type CanvasView =
  | { all: true; pad?: number }
  | { boards: readonly string[]; pad?: number }
  | { x: number; y: number; w: number; h: number; pad?: number }
  | { by: number }

/** The room at each side of a Canvas, in dp, that something drawn over it takes (catalogue 7). */
export interface CanvasInset {
  top?: number
  end?: number
  bottom?: number
  start?: number
}

/** The board of a Canvas whose live page plays (catalogue 7). */
export interface CanvasPlaying {
  board: string
  /** The page, as HtmlView's `src`. */
  src: HostFile
  /** The size it is laid out at; missing = the board's own. */
  page?: { w: number; h?: number }
}

/** Who works on a Canvas, and where (catalogue 7): x and y in fractions of the board, default its middle. */
export interface CanvasCursor {
  board: string
  x?: number
  y?: number
  /** Its name, at most 40 characters. */
  label: string
}

/** One thing of a Blocks (catalogue 7). */
export interface Block {
  /** Default done. */
  state?: BlockState
  /** 1 (the default) to 4: how many blocks wide it is. */
  w?: number
  /** In place of the ink. */
  hue?: Hue
}

/** The size an HtmlView's page is laid out at, in dp, whatever its box (catalogue 7). */
export interface PageSize {
  /** 240 to 3,840. */
  w: number
  /** 40 to 16,384; missing = as tall as the box lets it. */
  h?: number
  /** Its corners. */
  radius?: number
}

/** How far the person may change an HtmlView's width, and where it stops by itself (catalogue 7). */
export interface PageResize {
  min: number
  max: number
  /** At most 8. */
  stops?: readonly PageStop[]
}

export interface PageStop {
  w: number
  h?: number
  /** Its name, to a screen reader (`Phone`). */
  label: string
}

/** CodeView lines to mark, counted from `startLine`: `[12, [20, 24]]` marks 12 and 20 to 24. */
export type LineMarks = readonly (number | readonly [number, number])[]

/** All sides, `[vertical, horizontal]` or `[top, end, bottom, start]`, in dp. */
export type Padding = number | readonly [number, number] | readonly [number, number, number, number]

/**
 * A prop value bound to a field of the item a List template row draws
 * (`{"$item": "field.path"}` on the wire, design §5.5). Read a field of the
 * template's `row` argument to get one.
 */
export interface Binding<T = unknown> {
  readonly $item: string
  /** Type-only: the field's type. */
  readonly __value?: T
}

/** The `row` a List template receives: every field, at any depth, is a {@link Binding}. */
export type Bound<T> = {
  readonly [K in keyof T]-?: Binding<T[K]> &
    (NonNullable<T[K]> extends readonly unknown[]
      ? unknown
      : NonNullable<T[K]> extends object
        ? Bound<NonNullable<T[K]>>
        : unknown)
}

/** What every prop accepts: its value, a template binding, or null/undefined for the default. */
export type Prop<T> = T | Binding | null | undefined

/** A node of the tree (what a component's `ref` gives): only an anchor and a focus target. */
export interface NodeRef {
  readonly id: number
}
