/** The wall of files: every bucket's, or one's. */
import {
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  iii,
  type JSX,
  List,
  Row,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { copyLink, download, fileMenu, openFile, openFolder } from '../actions'
import type { Latest } from '../api'
import { type Band, bandsOf } from '../bands'
import { faceRead, wantFaces } from '../faces'
import type { Wall } from '../latest'
import { gap, isWide, Label, Notice, Piece, SLOTS, type Slot, tall, unit, Ways } from '../ui'

/** `above`: how much of the page's height is over the wall, its header apart. */
export function WallView(props: {
  wall: Wall
  inside?: boolean
  above?: number
  header?: JSX.Element
  empty?: JSX.Element
}) {
  const bands = createList<Band>({ key: 'key', kind: 'kind' })
  /** The file a person put in the large place: it stands before the others until something newer comes. */
  const [lead, setLead] = createSignal<string | null>(null)
  const idOf = (f: Latest) => `${f.bucket}/${f.key}`
  const shown = createMemo(() => {
    const files = props.wall.files()
    const at = lead() === null ? -1 : files.findIndex((f) => idOf(f) === lead())
    return at > 0 ? [files[at], ...files.slice(0, at), ...files.slice(at + 1)] : files
  })
  const high = (n: number) => tall(n, props.above)
  createEffect(() => wantFaces(shown()))
  createEffect(() =>
    bands.set(bandsOf(shown(), { wide: isWide(), column: unit(), inside: props.inside, face: faceRead })),
  )

  const fileAt = (b: Band, slot: Slot): Latest | undefined => shown()[b.at + SLOTS.indexOf(slot)]
  const largest = (b: Band, what: (f: Latest) => unknown) => {
    const f = fileAt(b, 'p0')
    if (f) void what(f)
  }
  const press = (b: Band, slot: Slot) => {
    const f = fileAt(b, slot)
    if (!f) return
    if (f.rest) openFolder(f.bucket, f.rest.prefix)
    else if (isWide() && b.at + SLOTS.indexOf(slot) > 0) setLead(idOf(f))
    else openFile(f)
  }
  const menu = async (b: Band, slot: Slot) => {
    const f = fileAt(b, slot)
    if (!f) return
    props.wall.hold(true)
    try {
      await fileMenu(null, f, {
        taken: (name) => props.wall.files().some((o) => o.bucket === f.bucket && o.key.endsWith(`/${name}`)),
        changed: () => void props.wall.again(),
      })
    } finally {
      props.wall.hold(false)
    }
  }
  const slots = (row: Parameters<typeof Piece>[0]['band'], of: readonly Slot[], height: () => number) =>
    of.map((slot) => <Piece band={row} slot={slot} height={height()} onPress={press} onMenu={menu} />)

  const label = (row: Parameters<typeof Piece>[0]['band']) => (
    <Label height={high(5)} wide={row.label}>
      <Text role="strong" text={row.title} maxLines={1} overflow="middle" />
      <Row gap={4}>
        <Text role="small" text={row.where} maxLines={1} />
        <Timestamp role="small" at={row.when} style="relative" />
      </Row>
    </Label>
  )

  return (
    <Column weight={1} gap={0}>
      <Show when={props.wall.waiting()}>
        {(n) => (
          <Notice
            tag="arrived"
            text={n() === 1 ? '1 new file' : `${n()} new files`}
            act={{ label: 'Show', run: () => props.wall.show() }}
          />
        )}
      </Show>
      <List
        testTag="wall"
        weight={1}
        source={bands}
        gap={gap()}
        onEndReached={() => props.wall.more()}
        header={props.header}
        empty={props.empty}
        templates={[
          (row) => (
            <Row gap={gap()} height={high(5)}>
              <Piece
                band={row}
                slot="p0"
                height={high(5)}
                onPress={press}
                onMenu={menu}
                over={
                  <Ways
                    band={row}
                    height={high(5)}
                    onOpen={(b) => largest(b, openFile)}
                    onLink={(b) => largest(b, (f) => copyLink(f.bucket, f.key))}
                    onDownload={(b) => largest(b, download)}
                  />
                }
              >
                {label(row)}
              </Piece>
              <Column weight={6} gap={gap()}>
                <Row gap={gap()}>{slots(row, ['p1', 'p2'], () => high(3))}</Row>
                <Row gap={gap()}>{slots(row, ['p3', 'p4'], () => high(2))}</Row>
              </Column>
            </Row>
          ),
          (row) => <Row gap={gap()}>{slots(row, SLOTS, () => high(3))}</Row>,
          (row) => (
            <Row>
              <Piece band={row} slot="p0" height={high(5)} onPress={press} onMenu={menu}>
                {label(row)}
              </Piece>
            </Row>
          ),
        ]}
      />
    </Column>
  )
}

export const openBucket = (bucket: string) => void iii.nav.push('bucket', { bucket })
