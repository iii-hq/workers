/**
 * The pieces the widgets share: the body shown before there is anything to
 * draw (reading, or the error), the empty state of a machine that lacks
 * the hardware, rows of Stats, and the NAME / CPU / MEMORY table of the
 * processes, workers and containers.
 */
import {
  Column,
  createEffect,
  createList,
  createMemo,
  For,
  Icon,
  type JSX,
  List,
  Row,
  Show,
  Stat,
  Text,
  useWidget,
} from '@iii-dev/native-ui'

/** `list` in rows of `n`. */
export function inRows<T>(list: readonly T[], n: number): T[][] {
  const out: T[][] = []
  for (let i = 0; i < list.length; i += n) out.push(list.slice(i, i + n))
  return out
}

/**
 * The body once `ready`; before, a muted "Reading…" line, or the error of
 * the read that failed (`<tag>-loading`, `<tag>-error`).
 */
export function Ready(props: { tag: string; ready: boolean; error: string; children: JSX.Element }) {
  return (
    <Show
      when={props.ready}
      fallback={
        <Show
          when={props.error}
          fallback={
            <Text testTag={`${props.tag}-loading`} tone="muted" role="small">
              Reading the machine…
            </Text>
          }
        >
          <Text testTag={`${props.tag}-error`} tone="danger" role="small" maxLines={3}>
            {props.error}
          </Text>
        </Show>
      }
    >
      {props.children}
    </Show>
  )
}

/** What a machine without the hardware shows (`<tag>-empty`); `brief` is the reason in an S cell's two lines. */
export function Missing(props: { tag: string; icon: string; title: string; text: string; brief?: string }) {
  // Not an EmptyState: its icon tile and title alone fill an S or M cell, and the reason would not show.
  const w = useWidget()
  const small = () => w.size() === 'S'
  return (
    <Column testTag={`${props.tag}-empty`} weight={1} gap={4} align="center" justify="center">
      <Icon name={props.icon} size={small() ? 20 : 24} tone="muted" />
      <Text testTag={`${props.tag}-empty-title`} role="strong" align="center" maxLines={2}>
        {props.title}
      </Text>
      <Text testTag={`${props.tag}-empty-text`} role="small" tone="muted" align="center" maxLines={small() ? 2 : 3}>
        {(small() && props.brief) || props.text}
      </Text>
    </Column>
  )
}

export type Hue = 'blue' | 'purple' | 'teal' | 'green' | 'amber' | 'rose'

export interface Tile {
  key: string
  label: string
  value: [string, string]
  hue: Hue
  icon?: string
  detail?: string
  series?: (number | null)[] | null
}

/**
 * Stats `per` to a row; the rows share the height, so each backdrop takes
 * what its text leaves (testTags `<tag>-<key>`). The rows follow `keys`;
 * each Stat follows its `tile(key)`, so a sample changes props, not nodes.
 */
export function Tiles(props: {
  tag: string
  keys: string[]
  tile: (key: string) => Tile
  per: number
  chart?: 'backdrop' | 'under'
}) {
  return (
    <For each={inRows(props.keys, props.per)}>
      {(row) => (
        <Row gap={8} weight={1} align="stretch">
          <For each={row}>
            {(key) => {
              const t = createMemo(() => props.tile(key))
              return (
                <Stat
                  testTag={`${props.tag}-${key}`}
                  weight={1}
                  label={t().label}
                  value={t().value[0]}
                  unit={t().value[1]}
                  icon={t().icon}
                  hue={t().hue}
                  detail={t().detail}
                  series={t().series ?? null}
                  chart={props.chart ?? 'backdrop'}
                />
              )
            }}
          </For>
        </Row>
      )}
    </For>
  )
}

export interface TableRow {
  key: string
  name: string
  cpu: string
  mem: string
  /** XL: a third figure (the PID, the process count), shown when `wide`. */
  extra: string
  wide: boolean
}

/**
 * NAME / CPU / MEMORY, the rows that fit (a List with `fit`): `<tag>-table`
 * holds the items, `<tag>-head` the header.
 */
/** The width of the XL column: a PID, a process count or a 12-character container ID. */
const EXTRA_W = 100

export function Table(props: { tag: string; rows: TableRow[]; extra?: string }) {
  const rows = createList<TableRow>({ key: 'key' })
  createEffect(() => rows.set(props.rows))
  const head = (text: string, width?: number) => (
    <Text role="micro" tone="muted" width={width} weight={width ? 0 : 1} align={width ? 'end' : 'start'}>
      {text}
    </Text>
  )
  return (
    <>
      <Row gap={8} testTag={`${props.tag}-head`}>
        {head('NAME')}
        <Show when={props.extra}>{head(props.extra as string, EXTRA_W)}</Show>
        {head('CPU', 56)}
        {head('MEMORY', 72)}
      </Row>
      <List
        testTag={`${props.tag}-table`}
        source={rows}
        fit
        weight={1}
        gap={6}
        templates={[
          (row) => (
            <Row gap={8}>
              <Text weight={1} maxLines={1} role="small">
                {row.name}
              </Text>
              <Text width={EXTRA_W} align="end" role="small" tone="muted" maxLines={1} visible={row.wide}>
                {row.extra}
              </Text>
              <Text width={56} align="end" role="smallStrong">
                {row.cpu}
              </Text>
              <Text width={72} align="end" role="small" tone="secondary">
                {row.mem}
              </Text>
            </Row>
          ),
        ]}
      />
    </>
  )
}

/**
 * The body a widget's box leaves under the header, conservatively: hosts send the cell or the body, and the
 * header with a subtitle takes about 74 of a cell's height (padding, title, subtitle, gap).
 */
export function body(box: { w: number; h: number }, size: string): { w: number; h: number } {
  const fallback = { S: [170, 170], M: [352, 170], L: [352, 352], XL: [716, 352] }[size] ?? [352, 170]
  const w = box.w || fallback[0]
  const h = box.h || fallback[1]
  return { w: Math.max(0, w - 30), h: Math.max(0, h - 74) }
}

/** A List row's height when `n` rows share the body's height `gap` apart: 24 to `most`. */
export function rowHeight(box: { w: number; h: number }, size: string, n: number, gap: number, most = 56): number {
  const h = body(box, size).h
  return Math.max(24, Math.min(most, Math.floor((h - gap * (Math.max(1, n) - 1)) / Math.max(1, n))))
}
