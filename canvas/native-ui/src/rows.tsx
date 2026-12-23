/** The canvases as rows, under the name of their project; and the screens with the words looked for. */

import {
  type Bound,
  createEffect,
  createList,
  type HostFile,
  type Hue,
  Image,
  type JSX,
  List,
  ListRow,
  type ListSource,
  Row,
  StatusDot,
  Text,
} from '@iii-dev/native-ui'
import type { Canvas, Found } from './model/api'
import { fileFor, type Group } from './model/library'
import { canvases, canvasLine, count } from './model/words'
import { clock, now } from './store'

/** A row's picture: the top of a screen in a square. */
const THUMB = 52

interface LibraryRow {
  key: string
  /** 0: a group's name. 1: a canvas. 2: a screen that was found. 3: one with no picture. */
  kind: 0 | 1 | 2 | 3
  id: string
  board: string | null
  title: string
  line: string
  hue: Hue
  dot: boolean
  file: HostFile | null
  selected: boolean
}

const EMPTY = { id: '', board: null, line: '', hue: 'none' as const, dot: false, file: null, selected: false }

const rowOf = (c: Canvas, line: string, picked: string | null): LibraryRow => {
  const file = fileFor(c.boards.find((b) => b.files.length)?.files ?? [], THUMB) ?? null
  const kind = file ? 1 : 3
  return { ...EMPTY, key: c.id, kind, id: c.id, title: c.title, line, file, selected: c.id === picked }
}

export type Rows = ListSource<LibraryRow>

/** The canvases, each group under its name; one group alone needs none. */
export function useCanvasRows(groups: () => readonly Group[], picked: () => string | null = () => null): Rows {
  const rows = createList<LibraryRow>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    const all = groups()
    rows.set(
      all.flatMap((group) => [
        ...(all.length > 1
          ? [
              {
                ...EMPTY,
                key: `head ${group.key}`,
                kind: 0 as const,
                title: group.name,
                line: String(group.canvases.length),
                hue: group.hue,
                dot: group.hue !== 'none',
              },
            ]
          : []),
        ...group.canvases.map((c) => rowOf(c, canvasLine(c, clock(), now()), picked())),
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
          const file = fileFor(b.files, THUMB) ?? null
          const key = `${c.id}/${b.board}`
          return {
            ...EMPTY,
            key,
            kind: file ? 2 : 3,
            id: c.id,
            board: b.board,
            title: b.title,
            line: c.title,
            file,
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
  onRefresh?: () => void
  header?: JSX.Element
  footer?: JSX.Element
  empty?: JSX.Element
}) {
  const press = (row: LibraryRow) => props.onPick(row.id, row.board)
  const menu = (row: LibraryRow) => props.onMenu?.(row.id)
  const row = (r: Bound<LibraryRow>) => (
    <ListRow
      title={r.title}
      subtitle={r.line}
      selected={r.selected}
      onPress={press}
      onLongPress={menu}
      leading={<Image file={r.file} width={THUMB} height={THUMB} fit="cover" anchor="top" radius={8} />}
    />
  )
  return (
    <List
      testTag={props.testTag}
      weight={1}
      source={props.source}
      onRefresh={props.onRefresh}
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
        row,
        (r: Bound<LibraryRow>) => (
          <ListRow
            title={r.title}
            subtitle={r.line}
            selected={r.selected}
            icon="layout-grid"
            onPress={press}
            onLongPress={menu}
          />
        ),
      ]}
    />
  )
}

export const groupLine = (group: Group): string => canvases(group.canvases.length)
export const hits = (found: Found, id: string): string =>
  count(found.canvases.find((c) => c.id === id)?.boards.length ?? 0, 'screen')
