/** The canvases as rows, under the name of their project; and the screens with the words looked for. */

import {
  type Bound,
  Column,
  createEffect,
  createList,
  type HostFile,
  type Hue,
  Image,
  type JSX,
  List,
  ListRow,
  type ListSource,
  type PictureRegion,
  Row,
  StatusDot,
  Text,
} from '@iii-dev/native-ui'
import type { Canvas, Found } from './model/api'
import { type Group, recent, thumb } from './model/library'
import { canvasLine } from './model/words'
import { clock, now } from './store'
import { ROW, usePull } from './ui'

/** A row's picture: the top of a screen in a square. */
const THUMB = 52

interface LibraryRow {
  key: string
  /** 0: a group's name. 1: a canvas, or a screen that was found. 2: one with no picture. 3: the older ones, not listed yet. */
  kind: 0 | 1 | 2 | 3
  id: string
  board: string | null
  title: string
  line: string
  hue: Hue
  dot: boolean
  file: HostFile | null
  region: PictureRegion | null
  selected: boolean
}

const EMPTY = {
  id: '',
  board: null,
  line: '',
  hue: 'none' as const,
  dot: false,
  file: null,
  region: null,
  selected: false,
}

const pictureOf = (of?: Parameters<typeof thumb>[0]): Pick<LibraryRow, 'kind' | 'file' | 'region'> => {
  const picture = of && thumb(of, THUMB, THUMB)
  return { kind: picture?.file ? 1 : 2, file: picture?.file ?? null, region: picture?.region ?? null }
}

const rowOf = (c: Canvas, line: string, picked: string | null): LibraryRow => {
  const of = c.boards.find((b) => b.files.length)
  return { ...EMPTY, ...pictureOf(of), key: c.id, id: c.id, title: c.title, line, selected: c.id === picked }
}

export type Rows = ListSource<LibraryRow>

/** Fewer older ones than this are listed with the others. */
const FEW = 3

/** The canvases, each group under its name; one group alone needs none. With `opened`, the older ones of a group are one line until it is in there. */
export function useCanvasRows(
  groups: () => readonly Group[],
  picked: () => string | null = () => null,
  opened?: () => ReadonlySet<string>,
): Rows {
  const rows = createList<LibraryRow>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    const all = groups()
    const listed = (group: Group): number => {
      const n = recent(group.canvases, now())
      const all = !opened || opened().has(group.key) || group.canvases.length - n < FEW
      // The one picked is always there.
      return all ? group.canvases.length : Math.max(n, group.canvases.findIndex((c) => c.id === picked()) + 1)
    }
    rows.set(
      all.flatMap((group) => [
        ...(all.length > 1
          ? [
              {
                ...EMPTY,
                key: `head ${group.key}`,
                kind: 0 as const,
                title: group.name,
                line: String(group.count),
                hue: group.hue,
                dot: group.hue !== 'none',
              },
            ]
          : []),
        ...group.canvases.slice(0, listed(group)).map((c) => rowOf(c, canvasLine(c, clock(), now()), picked())),
        ...(listed(group) < group.canvases.length
          ? [
              {
                ...EMPTY,
                key: `more ${group.key}`,
                kind: 3 as const,
                id: group.key,
                title: `${group.canvases.length - listed(group)} older`,
              },
            ]
          : []),
      ]),
    )
  })
  return rows
}

/** The screens that were found, each with the words around it. */
export function useFoundRows(found: () => Found | null, picked: () => string | null = () => null): Rows {
  const rows = createList<LibraryRow>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    rows.set(
      (found()?.canvases ?? []).flatMap((c) =>
        c.boards.map((b): LibraryRow => {
          const key = `${c.id}/${b.board}`
          return {
            ...EMPTY,
            ...pictureOf({ ...b, id: b.board }),
            key,
            id: c.id,
            board: b.board,
            title: b.title,
            line: c.title,
            selected: key === picked(),
          }
        }),
      ),
    )
  })
  return rows
}

export function CanvasList(props: {
  source: Rows
  testTag: string
  onPick: (id: string, board: string | null) => void
  onMenu?: (id: string) => void
  /** The older ones of a group are asked for. */
  onMore?: (group: string) => void
  /** Reads them again. */
  again?: () => Promise<unknown>
  header?: JSX.Element
  footer?: JSX.Element
  empty?: JSX.Element
}) {
  const pull = usePull(() => props.again?.() ?? Promise.resolve())
  const press = (row: LibraryRow) => props.onPick(row.id, row.board)
  const menu = (row: LibraryRow) => props.onMenu?.(row.id)
  const more = (row: LibraryRow) => props.onMore?.(row.id)
  const row = (r: Bound<LibraryRow>) => (
    <ListRow
      padding={ROW}
      title={r.title}
      subtitle={r.line}
      selected={r.selected}
      onPress={press}
      onLongPress={menu}
      leading={
        <Column padding={[8, 0]}>
          <Image file={r.file} width={THUMB} height={THUMB} fit="cover" anchor="top" region={r.region} radius={8} />
        </Column>
      }
    />
  )
  return (
    <List
      testTag={props.testTag}
      weight={1}
      source={props.source}
      refreshing={pull.refreshing}
      onRefresh={props.again && pull.onRefresh}
      header={props.header}
      footer={props.footer}
      empty={props.empty}
      templates={[
        (r: Bound<LibraryRow>) => (
          <Row gap={8} padding={[16, 16, 6, 16]}>
            <StatusDot hue={r.hue} visible={r.dot} />
            <Text role="small" tone="muted" weight={1} maxLines={1} text={r.title} />
            <Text role="small" tone="muted" text={r.line} />
          </Row>
        ),
        row,
        (r: Bound<LibraryRow>) => (
          <ListRow
            padding={ROW}
            title={r.title}
            subtitle={r.line}
            selected={r.selected}
            icon="layout-dashboard"
            onPress={press}
            onLongPress={menu}
          />
        ),
        (r: Bound<LibraryRow>) => (
          <ListRow padding={ROW} icon="chevron-down" title={r.title} tone="muted" onPress={more} />
        ),
      ]}
    />
  )
}
