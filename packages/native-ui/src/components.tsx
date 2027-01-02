/**
 * One component per catalog type (design §6, §10.3). Each creates its node,
 * keeps every prop in sync with a render effect (enums by name, `on*`
 * handlers into the `events` mask), and inserts its slots: `children` is
 * slot 0, the other slots are props named after them (`actions`, `top`,
 * `trailing`, …).
 */

import { createRenderEffect, getOwner, type JSX, untrack } from 'solid-js'
import { ENUMS } from './generated/catalog'
import { EVENTS } from './generated/events'
import * as LIMITS from './generated/limits'
import type {
  AvatarProps,
  BadgeProps,
  BandProps,
  BlocksProps,
  BoxProps,
  ButtonProps,
  CanvasProps,
  CardProps,
  ChartProps,
  CheckboxProps,
  ChipProps,
  CodeViewProps,
  ColumnProps,
  CompareProps,
  CountdownProps,
  CrewProps,
  DialProps,
  DiffProps,
  DividerProps,
  EmptyStateProps,
  FileFaceProps,
  FileViewProps,
  FlowProps,
  GaugeProps,
  HeadProps,
  HeatGridProps,
  HtmlViewProps,
  IconButtonProps,
  IconProps,
  ImageProps,
  LanesProps,
  ListDetailProps,
  ListRowProps,
  MarkdownProps,
  MessageFieldProps,
  MessageProps,
  MeterProps,
  PageProps,
  PinProps,
  PlacesProps,
  ProgressProps,
  RemoteScreenProps,
  RingProps,
  RoadProps,
  RowProps,
  ScrollProps,
  SegmentedProps,
  SentenceProps,
  SheetProps,
  SliderProps,
  SpacerProps,
  SpineProps,
  SpinnerProps,
  StatProps,
  StatusDotProps,
  StatusPanelProps,
  StepsProps,
  SwitchProps,
  TextFieldProps,
  TextProps,
  TilesProps,
  TimelineProps,
  TimePickerProps,
  TimestampProps,
  TreemapProps,
  ValueViewProps,
  VideoProps,
  WaveformProps,
  WidgetProps,
} from './generated/props'
import { type PickedFile, pickedFile } from './iii'
import { insert } from './renderer'
import { sameJson } from './runtime/diff'
import {
  checkSince,
  createNode,
  ElementNode,
  isBinding,
  recordProp,
  resendProp,
  sameValue,
  setHandler,
  setNamedProp,
  setProp,
  slotContainer,
  slotsOf,
  warnOnce,
} from './runtime/tree'
import type { JsonValue, LookRun, MessageText, TextRange, ValuePath } from './types'
import { valueAt } from './value'

type AnyProps = Record<string, unknown>

/** The `value` prop's tag, on every control that has one. */
const VALUE = 16

/** Keeps every plain prop and handler of `props` on `node`; `skip` names the ones the component owns. */
export function applyProps(node: ElementNode, props: AnyProps, skip?: ReadonlySet<string>): void {
  const slots = slotsOf(node)
  for (const key of Object.keys(props)) {
    if (key === 'children' || key === 'ref' || key in slots || skip?.has(key)) continue
    createRenderEffect(() => setNamedProp(node, key, props[key]))
  }
  const ref = props.ref
  if (typeof ref === 'function') untrack(() => ref(node))
}

/** Inserts the slot props of `props` (slot 0 takes `children` and, when it has another name, that prop too). */
export function applySlots(node: ElementNode, props: AnyProps): void {
  let hasChildrenSlot = false
  for (const [name, [slot, , template]] of Object.entries(slotsOf(node))) {
    if (template) continue
    if (slot === 0) {
      hasChildrenSlot = true
      const named = name !== 'children' && name in props
      const kids = 'children' in props
      if (named && kids) insert(node, () => [props[name], props.children] as JSX.Element)
      else if (named) insert(node, () => props[name] as JSX.Element)
      else if (kids) insert(node, () => props.children as JSX.Element)
    } else if (name in props) {
      checkSince(`${node.typeName}.${name}`)
      insert(slotContainer(node, slot), () => props[name] as JSX.Element)
    }
  }
  if (!hasChildrenSlot && 'children' in props && props.children != null) {
    warnOnce(
      `${node.typeName} takes no children (its slots are props: ${Object.keys(slotsOf(node)).join(', ') || 'none'})`,
    )
  }
}

function make<P>(typeName: string): (props: P) => JSX.Element {
  const component = (props: P) => {
    const node = createNode(typeName)
    applyProps(node, props as AnyProps)
    applySlots(node, props as AnyProps)
    return node as unknown as JSX.Element
  }
  Object.defineProperty(component, 'name', { value: typeName })
  return component
}

/** The text of JSX children: strings and numbers joined; one template binding passes through. */
function childText(value: unknown, typeName: string): unknown {
  while (typeof value === 'function') value = value()
  if (value === undefined) return undefined
  if (value === null || typeof value === 'boolean') return ''
  if (typeof value === 'string' || typeof value === 'number') return String(value)
  if (isBinding(value)) return value
  if (Array.isArray(value)) {
    const parts = value.map((v) => childText(v, typeName)).filter((v) => v !== undefined && v !== '')
    if (parts.length === 1) return parts[0]
    if (parts.some(isBinding)) {
      warnOnce(`${typeName}: a template binding cannot be joined with other text; the host does not format`)
      return parts.filter((p) => !isBinding(p)).join('')
    }
    return parts.join('')
  }
  if (value instanceof ElementNode) {
    warnOnce(`${typeName} holds text only; ${value.typeName} inside it is ignored`)
    return ''
  }
  return String(value)
}

const TEXT_PROP = new Set(['text'])

function makeText<P>(typeName: string): (props: P) => JSX.Element {
  const component = (props: P) => {
    const p = props as AnyProps
    const node = createNode(typeName)
    applyProps(node, p, TEXT_PROP)
    if ('text' in p || 'children' in p) {
      createRenderEffect(() =>
        setNamedProp(node, 'text', p.text !== undefined ? p.text : childText(p.children, typeName)),
      )
    }
    return node as unknown as JSX.Element
  }
  Object.defineProperty(component, 'name', { value: typeName })
  return component
}

/**
 * Re-sends the value a Switch or Segmented shows when the app did not take
 * the person's change (the host shows it optimistically until the next set).
 */
function resyncAfter(node: ElementNode, event: number, prop: number, encode: (arg: unknown) => unknown): void {
  node.afterEvent = (ev, args) => {
    if (ev !== event) return
    const current = node.props.has(prop) ? node.props.get(prop) : defaultOf(node, prop)
    if (!sameValue(current, encode(args[0]))) resendProp(node, prop)
  }
}

const COMMIT_OWN = new Set(['onCommit'])

/**
 * A control the finger drags (Slider, Dial): the host moves it by itself and
 * ignores `value` meanwhile, so the value is checked once, at `commit`: the
 * node subscribes to it whenever the app listens to either event.
 */
function dragged<P>(typeName: string): (props: P) => JSX.Element {
  const component = (props: P) => {
    const p = props as AnyProps
    const node = createNode(typeName)
    applyProps(node, p, COMMIT_OWN)
    if ('onCommit' in p || 'onChange' in p) {
      createRenderEffect(() => {
        const onCommit = p.onCommit
        const listens = typeof onCommit === 'function'
        setHandler(
          node,
          EVENTS.commit,
          listens ? (onCommit as (value: number) => void) : typeof p.onChange === 'function' ? () => {} : undefined,
        )
      })
    }
    resyncAfter(node, EVENTS.commit, VALUE, (v) => v)
    return node as unknown as JSX.Element
  }
  Object.defineProperty(component, 'name', { value: typeName })
  return component
}

/** What Solid keeps of what an effect read: a signal, or a memo (which has `fn`). */
type Read = { value: unknown; fn?: unknown }

/** Whether `value`, just read in this effect, is what a signal itself holds, not something made or picked out of one. */
function isHeld(value: unknown): boolean {
  const { sources } = getOwner() as unknown as { sources: Read[] | null }
  return sources?.every((s) => s.value === value && !s.fn) ?? false
}

/**
 * A picture or a recording, which the person moves too. `prop` (region, at)
 * asks the host to go to a place, and `event` (onRegion, onTime) says that
 * the person may be somewhere else since. From then on the same place goes
 * out again when the signal that holds it is set again. A place computed in
 * the JSX, or read out of data that a poll replaces, goes out only when it
 * changes: its effect runs for other reasons too, and the picture would be
 * pulled back while the person moves it.
 */
function placed<P>(typeName: string, prop: string, event: string): (props: P) => JSX.Element {
  const own = new Set([prop, event])
  const component = (props: P) => {
    const p = props as AnyProps
    const node = createNode(typeName)
    const tag = node.spec.props[prop][0]
    let left = false
    applyProps(node, p, own)
    if (prop in p) {
      createRenderEffect(() => {
        const value = p[prop]
        const again = left && isHeld(value)
        const before = node.props.get(tag)
        setNamedProp(node, prop, value)
        if (!sameValue(before, node.props.get(tag))) left = false
        else if (again) {
          left = false
          resendProp(node, tag)
        }
      })
    }
    if (event in p) {
      createRenderEffect(() => {
        const handler = p[event]
        const heard = (...args: unknown[]) => {
          left = true
          ;(handler as (...args: unknown[]) => void)(...args)
        }
        setNamedProp(node, event, typeof handler === 'function' ? heard : undefined)
      })
    }
    return node as unknown as JSX.Element
  }
  Object.defineProperty(component, 'name', { value: typeName })
  return component
}

/**
 * A type whose `prop` asks for something each time it is set, with the value
 * it had too (Canvas `view`, HtmlView `page`; catalogue 7): the same value
 * goes out again whenever the signal that holds it is set. One made in the
 * JSX goes out when it changes, as `placed`'s: its effect runs for other
 * reasons too.
 */
function asking<P>(typeName: string, prop: string): (props: P) => JSX.Element {
  const own = new Set([prop])
  const component = (props: P) => {
    const p = props as AnyProps
    const node = createNode(typeName)
    const tag = node.spec.props[prop][0]
    applyProps(node, p, own)
    if (prop in p) {
      createRenderEffect(() => {
        const value = p[prop]
        const again = isHeld(value)
        const before = node.props.get(tag)
        setNamedProp(node, prop, value)
        if (again && before !== undefined && sameValue(before, node.props.get(tag))) resendProp(node, tag)
      })
    }
    applySlots(node, p)
    return node as unknown as JSX.Element
  }
  Object.defineProperty(component, 'name', { value: typeName })
  return component
}

function defaultOf(node: ElementNode, tag: number): unknown {
  for (const spec of Object.values(node.spec.props)) if (spec[0] === tag) return spec[2] ?? null
  return undefined
}

// ── Layout ──────────────────────────────────────────────────────────────────

export const Column = /* @__PURE__ */ make<ColumnProps>('Column')
export const Row = /* @__PURE__ */ make<RowProps>('Row')
/**
 * Its children on top of each other. Catalogue 13: `above` is what lies over
 * the page on top of it, until `onDismiss`, and `hover` what shows at its end
 * while a pointer is over it. Neither takes room.
 */
export const Box = /* @__PURE__ */ make<BoxProps>('Box')

/**
 * A Column filled with the worker's own colour, its tile's (catalogue 10):
 * what is in it is drawn in the ink of that colour. A Band in a Band is a
 * shade deeper. Catalogue 13: `fill` is a colour of your own, #RRGGBB.
 */
export const Band = /* @__PURE__ */ make<BandProps>('Band')

/**
 * The first line of a message (catalogue 10): the worker's glyph, a title,
 * what the thing is called there and one small control. In a Band it is in
 * its ink.
 */
export const Head = /* @__PURE__ */ make<HeadProps>('Head')

/**
 * One thing in the place it is in, out of a few (catalogue 10): the
 * children are the thing, on a sheet of the worker's colour in the place
 * `at`. Move `at` when `onSelect` says that another was pressed.
 */
export const Places = /* @__PURE__ */ make<PlacesProps>('Places')
export const Scroll = /* @__PURE__ */ make<ScrollProps>('Scroll')
export const Spacer = /* @__PURE__ */ make<SpacerProps>('Spacer')
export const Divider = /* @__PURE__ */ make<DividerProps>('Divider')

// ── Content ─────────────────────────────────────────────────────────────────

export const Text = /* @__PURE__ */ makeText<TextProps>('Text')
export const Icon = /* @__PURE__ */ make<IconProps>('Icon')
export const Badge = /* @__PURE__ */ makeText<BadgeProps>('Badge')
export const StatusDot = /* @__PURE__ */ make<StatusDotProps>('StatusDot')
export const Spinner = /* @__PURE__ */ make<SpinnerProps>('Spinner')
export const Progress = /* @__PURE__ */ make<ProgressProps>('Progress')
export const EmptyState = /* @__PURE__ */ make<EmptyStateProps>('EmptyState')

/**
 * A picture: `src`, a small data URI, or `file`, one the worker has and the
 * app fetches by itself (catalogue 6). `region` shows a part of it, `point`
 * draws a pointer on it, `zoom` lets the person enlarge it; `onPress(x, y)`
 * says where, in fractions of the whole picture.
 */
export const Image = /* @__PURE__ */ placed<ImageProps>('Image', 'region', 'onRegion')
export const StatusPanel = /* @__PURE__ */ make<StatusPanelProps>('StatusPanel')

/**
 * CommonMark (GFM tables, strikethrough, autolinks) drawn by the app's chat
 * renderer; the JSX children become its `text`. The host never opens a
 * link: a tap is `onLink(href)`, and the script decides (`iii.openUrl`,
 * `iii.nav.push`). Without `onLink`, a tap on a link does nothing.
 */
export const Markdown = /* @__PURE__ */ makeText<MarkdownProps>('Markdown')

/**
 * A person or an agent: the initials of `name` (in a color picked from it,
 * the same on every host), an `image` (a data URI) or an `icon`, with an
 * optional status dot.
 */
export const Avatar = /* @__PURE__ */ make<AvatarProps>('Avatar')

/**
 * A moment (`at`, epoch ms) formatted by the host in the person's locale:
 * relative ("5 min ago"), short ("5m"), elapsed ("4:05", a running timer),
 * or a date and time. The host redraws it as time passes; the script sends
 * nothing more.
 */
export const Timestamp = /* @__PURE__ */ make<TimestampProps>('Timestamp')

/**
 * Code in the app's code theme: `language` colors what the host knows
 * (`diff` colors added and removed lines), with optional line numbers and
 * marked lines. `onSelect(line)` gets the line tapped.
 */
export const CodeView = /* @__PURE__ */ makeText<CodeViewProps>('CodeView')

// ── Inputs ──────────────────────────────────────────────────────────────────

export const Button = /* @__PURE__ */ makeText<ButtonProps>('Button')
export const IconButton = /* @__PURE__ */ make<IconButtonProps>('IconButton')
export const Chip = /* @__PURE__ */ makeText<ChipProps>('Chip')

const TEXT_FIELD_OWN = new Set(['value', 'onChange'])

/**
 * An uncontrolled text field (design §5.6): the text belongs to the host.
 * `onChange(text)` gets each edit of the person; `value` is only a write,
 * sent with the count of edits this field has seen, and the host drops it
 * when the person typed again meanwhile. Keep `value` in a signal that
 * `onChange` updates; a write equal to the host's text is not sent (it
 * would move the cursor to the end).
 */
export function TextField(props: TextFieldProps): JSX.Element {
  const p = props as AnyProps
  const node = createNode('TextField')
  applyProps(node, p, TEXT_FIELD_OWN)
  let count = 0
  let hostText = ''
  let wanted: string | undefined
  if ('value' in p || 'onChange' in p) {
    node.onText = (c, text) => {
      count = c
      hostText = text
      recordProp(node, VALUE, [text, c])
      ;(p.onChange as ((text: string) => void) | undefined)?.(text)
    }
    // Subscribing to change turns the text entries on.
    setHandler(node, EVENTS.change, () => {})
  }
  node.onRevive = () => {
    // A new host node starts empty with no edits.
    count = 0
    hostText = ''
    hostText = wanted ?? ''
    if (wanted !== undefined) recordProp(node, VALUE, [wanted, 0])
  }
  if ('value' in p) {
    createRenderEffect(() => {
      const v = p.value
      if (v === undefined) return
      const text = v === null ? '' : String(v)
      wanted = text
      if (text === hostText) {
        recordProp(node, VALUE, [text, count])
        return
      }
      hostText = text
      setProp(node, VALUE, [text, count])
    })
  }
  return node as unknown as JSX.Element
}

const FIELD_OWN = new Set(['value', 'onChange', 'look', 'onSubmit', 'onKey', 'onFiles'])
const LOOK = 19

/**
 * Where a message is written (catalogue 13): a text that grows with its
 * words and has no box of its own; a `Card kind="raised"` around it is what
 * one sees. The text is the host's, as a TextField's, and `onChange(text,
 * caret)` says each edit and each move of the caret.
 *
 * `value` is a write: a string puts the caret at the end, `{ text, caret }`
 * where it goes on, and `replaceRange` makes one that finishes a word in the
 * middle of a sentence. Keep it in a signal that `onChange` sets. A text the
 * field has already is not written, wherever its `caret` is.
 *
 * `look` says how parts of the text look, worked out by the script for the
 * text it got; the app moves them along with what is typed until the next
 * one. While a list of names is open, `keys` are its keys and `onKey` gets
 * them. Enter on a keyboard with keys is `onSubmit`; on a phone's it is a new
 * line, so a page has a button to send too. With `takesFiles`, files that are
 * pasted or dropped are `onFiles`, each like one of `iii.files.pick`.
 *
 * An iii app of an older catalogue draws its neutral placeholder: ask
 * `drawsCatalog(13)` and use a TextField there.
 */
export function MessageField(props: MessageFieldProps): JSX.Element {
  const p = props as AnyProps
  const node = createNode('MessageField')
  applyProps(node, p, FIELD_OWN)
  let count = 0
  let hostText = ''
  const runsSent = () => (node.props.get(LOOK) as [unknown[], number] | undefined)?.[0] ?? []
  /** Calls the handler `name` as it is now. */
  const tell = (name: string, ...args: unknown[]) => (p[name] as ((...args: unknown[]) => void) | undefined)?.(...args)
  const takes = (key: string) => typeof p.onKey === 'function' && !!(p.keys as string[] | undefined)?.includes(key)
  const hear = (name: string, event: number, handler: (...args: any[]) => void) =>
    createRenderEffect(() => setHandler(node, event, typeof p[name] === 'function' ? handler : undefined))
  // Subscribing to change turns the text entries on.
  setHandler(node, EVENTS.change, () => {})
  node.onText = (c, text, caret = [text.length, text.length]) => {
    count = c
    hostText = text
    recordProp(node, VALUE, [text, c])
    tell('onChange', text, caret)
  }
  // A list can open or close in the same moment as a key: what the script has now decides, and the host may not know it yet.
  hear('onSubmit', EVENTS.submit, (text) => (takes('enter') ? tell('onKey', 'enter') : tell('onSubmit', text)))
  hear('onKey', EVENTS.shortcut, (key) => {
    if (takes(key)) tell('onKey', key)
    else if (key === 'enter') tell('onSubmit', hostText)
  })
  hear('onFiles', EVENTS.drop, (files: PickedFile[], refused) => tell('onFiles', files.map(pickedFile), refused))
  node.onRevive = () => {
    // A new host node starts empty with no edits: it gets the text the last one had.
    count = 0
    recordProp(node, VALUE, [hostText, 0])
    if (node.props.has(LOOK)) recordProp(node, LOOK, [runsSent(), 0])
  }
  // One effect for both: the host has to get a text before the look that is for it.
  createRenderEffect<unknown>((before) => {
    const value = p.value as string | MessageText | null | undefined
    const look = (p.look ?? []) as readonly LookRun[]
    if (value !== before && value !== undefined) {
      const { text, caret } = typeof value === 'string' || !value ? { text: value ?? '' } : (value as MessageText)
      const written = text.replace(/\r\n?/g, '\n')
      if (written !== hostText) {
        hostText = written
        setProp(node, VALUE, caret ? [written, count, caret] : [written, count])
      }
    }
    const runs = look.slice(0, LIMITS.maxFieldRuns).map((r) => [r.from, r.to, ENUMS.textLook.indexOf(r.as)])
    // From nothing to nothing: a plain text sends no look with each letter.
    if (runs.length || runsSent().length) setProp(node, LOOK, [runs, count])
    return value
  })
  return node as unknown as JSX.Element
}

/**
 * `text` with `by` in the place of `range`, and the caret after it: what a
 * MessageField is given to finish `@bi` as `@Bia ` in the middle of a sentence.
 */
export function replaceRange(text: string, range: TextRange, by: string): Required<MessageText> {
  const at = range[0] + by.length
  return { text: text.slice(0, range[0]) + by + text.slice(range[1]), caret: [at, at] }
}

export function Switch(props: SwitchProps): JSX.Element {
  const node = createNode('Switch')
  applyProps(node, props as AnyProps)
  resyncAfter(node, EVENTS.change, 16, (v) => v === true)
  return node as unknown as JSX.Element
}

/**
 * A check box with its label (`text`, or the JSX children). Like Switch,
 * the host shows the new state at once and sends `onChange(checked)`; keep
 * `checked` in a signal the handler updates, or the host goes back to it.
 */
export function Checkbox(props: CheckboxProps): JSX.Element {
  const p = props as AnyProps
  const node = createNode('Checkbox')
  applyProps(node, p, TEXT_PROP)
  if ('text' in p || 'children' in p) {
    createRenderEffect(() =>
      setNamedProp(node, 'text', p.text !== undefined ? p.text : childText(p.children, 'Checkbox')),
    )
  }
  resyncAfter(node, EVENTS.change, 16, (v) => v === true)
  return node as unknown as JSX.Element
}

export function Segmented(props: SegmentedProps): JSX.Element {
  const node = createNode('Segmented')
  applyProps(node, props as AnyProps)
  resyncAfter(node, EVENTS.select, 17, (v) => (typeof v === 'number' ? Math.trunc(v) : 0))
  return node as unknown as JSX.Element
}

/**
 * A track with a thumb (catalogue 5): `onChange(value)` while it moves,
 * `onCommit(value)` when the person lets go. The host moves the thumb by
 * itself; keep `value` in a signal one of the two updates, or the thumb goes
 * back. Do the slow work (a save, a call) in `onCommit`.
 */
export const Slider = /* @__PURE__ */ dragged<SliderProps>('Slider')

/**
 * The platform's time, date or date-and-time picker, open in the page
 * (catalogue 5). Its value is what a clock shows, as text (`09:30`,
 * `2026-12-18`, `2026-12-18T09:30`), without a zone: pass it on with the
 * zone's name and let the worker find the instant.
 */
export function TimePicker(props: TimePickerProps): JSX.Element {
  const node = createNode('TimePicker')
  applyProps(node, props as AnyProps)
  resyncAfter(node, EVENTS.change, VALUE, (v) => v)
  return node as unknown as JSX.Element
}

/**
 * A sentence with gaps the person fills (catalogue 5): `onSelect(slot)` says
 * which was tapped; show its editor (a TimePicker, chips) under it and put
 * the answer in the slot's `text`.
 */
export const Sentence = /* @__PURE__ */ make<SentenceProps>('Sentence')

// ── Collections (List, Mosaic and DataGrid live in list.ts) ─────────────────────────────────────

export const ListRow = /* @__PURE__ */ make<ListRowProps>('ListRow')
export const Card = /* @__PURE__ */ make<CardProps>('Card')

/**
 * Lanes side by side (columns) or one per page under a tab strip: the host
 * picks from its width and `laneWidth`. Its children are the lanes, one per
 * title, in order (usually a `List` each). `onSelect(index)` is optimistic
 * like Segmented's: keep `selected` in a signal it updates, or the host
 * goes back to the lane `selected` says.
 */
export function Lanes(props: LanesProps): JSX.Element {
  const node = createNode('Lanes')
  applyProps(node, props as AnyProps)
  applySlots(node, props as AnyProps)
  resyncAfter(node, EVENTS.select, 18, (v) => (typeof v === 'number' ? Math.trunc(v) : 0))
  return node as unknown as JSX.Element
}

// ── Data ────────────────────────────────────────────────────────────────────

/**
 * A figure with its label (the value formatted by the script), an optional
 * change (`delta`), a detail line and a sparkline of `series`. A tile for
 * a dashboard row.
 */
export const Stat = /* @__PURE__ */ make<StatProps>('Stat')

/**
 * Line, area or bar chart of one or several series, drawn by the host (no
 * per-point nodes): optional axes, thresholds and a legend; a tap or a
 * scrub shows a readout, and `onSelect(index)` gets the point let go on.
 */
export const Chart = /* @__PURE__ */ make<ChartProps>('Chart')

/** A ring or a half ring filled to `value` (0..1), turning warning and danger past its thresholds. */
export const Gauge = /* @__PURE__ */ make<GaugeProps>('Gauge')

/** One bar split into colored segments (`values` out of `max`), with an optional legend. */
export const Meter = /* @__PURE__ */ make<MeterProps>('Meter')

/** Steps or milestones with a state each (pending, active, done, blocked, failed, skipped), down a rail or across. */
export const Steps = /* @__PURE__ */ make<StepsProps>('Steps')

/** The bars of a recording's loudness (`peaks`), with the played part and markers; `onSelect(fraction)` gets a seek. */
export const Waveform = /* @__PURE__ */ make<WaveformProps>('Waveform')

/**
 * The time left until `until`, counted by the host (catalogue 5): digits, a
 * ring, words or a bar. No timer in the script; `onEnd` comes once, when it
 * reaches zero.
 */
export const Countdown = /* @__PURE__ */ make<CountdownProps>('Countdown')

/**
 * Lanes over one axis of time, with what ran and what will (catalogue 5):
 * marks are solid up to now and hollow after it, by the host's clock.
 * `onSelect(track, mark)` gets the lane, and the mark when one was hit.
 */
export const Timeline = /* @__PURE__ */ make<TimelineProps>('Timeline')

/**
 * A day on a 24 hour face (catalogue 5), with a hand the person turns:
 * `onChange(minute)` while it moves, `onCommit(minute)` when they let go.
 * Keep `value` in a signal, as Slider's.
 */
export const Dial = /* @__PURE__ */ dragged<DialProps>('Dial')

/** Rows by columns of small cells, days by hours (catalogue 5): dots, a level or a tone each; `onSelect(row, column)`. */
export const HeatGrid = /* @__PURE__ */ make<HeatGridProps>('HeatGrid')

/**
 * Any JSON value drawn by its types (catalogue 5); `editable` gives each
 * field its control and `onEdit(path, value)` each change: put it in the
 * value with `withValueAt`, or the field goes back. `base` marks what
 * changed since. `hints` say what the JSON does not (a choice, a time).
 */
export function ValueView(props: ValueViewProps): JSX.Element {
  const node = createNode('ValueView')
  applyProps(node, props as AnyProps)
  node.afterEvent = (event, [path, value]) => {
    if (event !== EVENTS.edit || !Array.isArray(path)) return
    const box = node.props.get(VALUE)
    const now = Array.isArray(box) ? valueAt(box[0] as JsonValue, path as ValuePath) : undefined
    if (!sameJson(now, value)) resendProp(node, VALUE)
  }
  return node as unknown as JSX.Element
}

/**
 * What changed between two JSON values, worked out by the host (catalogue
 * 5): in one line each, or old over new. `kind="words"` (catalogue 6) is for
 * two texts: one paragraph with what went struck through and what came marked.
 */
export function Diff(props: DiffProps): JSX.Element {
  const node = createNode('Diff')
  applyProps(node, props as AnyProps)
  if ('kind' in props) {
    createRenderEffect(() => {
      if (props.kind === 'words') checkSince('Diff kind="words"', 6)
    })
  }
  return node as unknown as JSX.Element
}

/** Shares of a whole as tiles (catalogue 5): `onSelect(id)` on a tap, `onOpen(id)` to go inside. */
export const Treemap = /* @__PURE__ */ make<TreemapProps>('Treemap')

/** What goes from where to where (catalogue 5): two or three columns of nodes joined by ribbons. */
export const Flow = /* @__PURE__ */ make<FlowProps>('Flow')

// ── Page chrome, overlays, high level ───────────────────────────────────────

export const Page = /* @__PURE__ */ make<PageProps>('Page')
export const ListDetail = /* @__PURE__ */ make<ListDetailProps>('ListDetail')

/**
 * Catalogue 4: a widget view's root, as `Page` is a page's. The host draws
 * the frame, the header (the declaration's icon, then `title`, `subtitle`,
 * `badge`) and the tap (`open`, `openParams`); the children are the body,
 * which never scrolls.
 */
export const Widget = /* @__PURE__ */ make<WidgetProps>('Widget')

/**
 * Catalogue 10: the root of a message of the Chat. `defineMessage` makes it
 * around what its view gives: an app doesn't write it.
 */
export const Message = /* @__PURE__ */ make<MessageProps>('Message')
export const Sheet = /* @__PURE__ */ make<SheetProps>('Sheet')
export const RemoteScreen = /* @__PURE__ */ placed<RemoteScreenProps>('RemoteScreen', 'region', 'onRegion')

/**
 * A recording the worker has (catalogue 6), played in the page: nothing is
 * fetched until the person taps it or `at` asks for a moment. `marks` are
 * moments on its bar, `at` goes to one, `onTime(seconds, playing)` follows it.
 */
export const Video = /* @__PURE__ */ placed<VideoProps>('Video', 'at', 'onTime')

/**
 * A page of HTML somebody published (catalogue 6), with its own script, in a
 * sealed box: no network, nothing kept, no way to the app or to `iii`.
 * `onLink(href)` gets the link pressed; the page itself goes nowhere.
 * `page` (catalogue 7) lays it out at a size of its own, scaled to fit, and
 * `resize` lets the person change that width: `onFrame(w, h, scale)` says
 * the size as it is, `onEnd(w, h)` the one they left it at.
 */
export const HtmlView = /* @__PURE__ */ asking<HtmlViewProps>('HtmlView', 'page')

// ── The canvas (catalogue 7) ────────────────────────────────────────────────

/**
 * A surface with pictures at their places, that the person moves and
 * enlarges. The app has the camera, the gestures and the files: the script
 * gives `boards` and hears `onPress(board, x, y)`. `view` asks for a place
 * each time its signal is set, the same place too; `onRegion` says where it
 * came to rest. `playing` puts a board's live page in its place, and `bar`
 * is what can be done with the selected one.
 */
export const Canvas = /* @__PURE__ */ asking<CanvasProps>('Canvas', 'view')

/** Before and after of one picture (catalogue 7), cut at a line the person drags, side by side, or one while it is held. */
export const Compare = /* @__PURE__ */ make<CompareProps>('Compare')

/**
 * What a file looks like, small (catalogue 12): its picture, its first page, the bars of a table, a palette, a sound's
 * wave, its first words, and its ending and name when there is nothing better. The app reads it and draws it, in
 * colours that are the same in both themes; the script says which file it is. It fills the box it is in.
 */
export const FileFace = /* @__PURE__ */ make<FileFaceProps>('FileFace')

/**
 * One file, whole, in the app's own viewer (catalogue 12): a PDF, a text, a table, JSON, Markdown, what is in a ZIP. The
 * app reads it, draws it and has the find and the zoom; the script says which file it is, and which version of it
 * (`file.key`), and hears only of a step to the next one and of a failure. One on a page; it fills the box it is in.
 */
export const FileView = /* @__PURE__ */ make<FileViewProps>('FileView')

/** A block for each thing (catalogue 7): done, being done, to come. `label` says it to a screen reader. */
export const Blocks = /* @__PURE__ */ make<BlocksProps>('Blocks')

/** A note's number as a Canvas draws it (catalogue 7), beside the note's words in a list. */
export const Pin = /* @__PURE__ */ make<PinProps>('Pin')

// ── Made of parts (catalogue 8) ─────────────────────────────────────────────

/**
 * How far something made of parts is: the whole inside, an arc for each of
 * its pieces outside. `onSelect(id)` gets the arc tapped, null in the middle.
 */
export const Ring = /* @__PURE__ */ make<RingProps>('Ring')

/** Where something is between its start, the day it is due and the day it will land (catalogue 8). */
export const Road = /* @__PURE__ */ make<RoadProps>('Road')

/** An i for each thing, done, going on or to come, on one line (catalogue 10): checks, or the runs of a day. */
export const Crew = /* @__PURE__ */ make<CrewProps>('Crew')

/**
 * A board of tiles that arranges itself by its width (catalogue 8): the
 * children are the tiles, one for each of `ids`, and `layouts` says which
 * stands where from which width on.
 */
export const Tiles = /* @__PURE__ */ make<TilesProps>('Tiles')

/** A line of time down the page (catalogue 8): one child per entry of `items`, each with its date and its mark. */
export const Spine = /* @__PURE__ */ make<SpineProps>('Spine')
