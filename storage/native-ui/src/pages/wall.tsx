/** The wall of files: every bucket's, or one's. The app places the pieces, draws their faces and moves them. */
import {
  Band,
  Button,
  createEffect,
  createList,
  createSignal,
  FileFace,
  iii,
  type JSX,
  Mosaic,
  Row,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { copyLink, download, fileMenu, openFile, openFolder } from '../actions'
import type { Latest } from '../api'
import type { Wall } from '../latest'
import { WALL } from '../layout'
import { idOf, type Piece, pieceOf } from '../piece'
import { Label } from '../ui'

export function WallView(props: { wall: Wall; inside?: boolean; header?: JSX.Element; empty?: JSX.Element }) {
  const pieces = createList<Piece>({ key: 'id' })
  /** The file a person put in the large place: it stays there until another is put. */
  const [lead, setLead] = createSignal<string | null>(null)
  /** One for each file it had already: one more file is one more piece to make and to compare. */
  const made = new WeakMap<Latest, Piece>()
  const piece = (f: Latest) => {
    const was = made.get(f) ?? pieceOf(f, props.inside)
    made.set(f, was)
    return was
  }
  createEffect(() => pieces.set(props.wall.files().map(piece)))

  const at = (id: unknown): Latest | undefined => props.wall.files().find((f) => idOf(f) === id)
  const alone = () => props.wall.files().filter((f) => !f.rest)
  const around = { files: alone, changed: () => void props.wall.again() }
  const open = (id: unknown) => {
    const f = at(id)
    if (f?.rest) openFolder(f.bucket, f.rest.prefix)
    else if (f) openFile(f, around)
  }
  const menu = (id: unknown) => {
    const f = at(id)
    if (!f) return
    void fileMenu(null, f, {
      taken: (name) => props.wall.files().some((o) => o.bucket === f.bucket && o.key.endsWith(`/${name}`)),
      changed: around.changed,
    })
  }
  const large = (what: (f: Latest) => unknown) => (p: Piece) => {
    const f = at(p.id)
    if (f) void what(f)
  }

  return (
    <Mosaic
      testTag="wall"
      weight={1}
      source={pieces}
      wide={WALL.wide}
      narrow={WALL.narrow}
      lead={lead() ?? undefined}
      arrived={{ one: '1 new file', many: '{n} new files' }}
      onSelect={(id) => setLead(String(id))}
      onOpen={open}
      onLongPress={menu}
      onEndReached={() => props.wall.more()}
      header={props.header}
      empty={props.empty}
      piece={(row) => (
        <FileFace
          name={row.name}
          mime={row.mime as never}
          size={row.size}
          file={row.file as never}
          pictures={row.pictures as never}
          over={row.over as never}
          a11yLabel={row.said as never}
        />
      )}
      label={(row) => (
        <Label>
          <Text role="strong" text={row.name} maxLines={1} overflow="middle" />
          <Row gap={4}>
            <Text role="small" text={row.where} maxLines={1} />
            <Timestamp role="small" at={row.when} style="relative" />
          </Row>
        </Label>
      )}
      actions={(row) => (
        <Band ground="black" visible={row.alone} padding={4}>
          <Row gap={2} align="center">
            <Button kind="ghost" small onPress={large((f) => openFile(f, around))}>
              Open
            </Button>
            <Button kind="ghost" small onPress={large((f) => copyLink(f.bucket, f.key))}>
              Copy link
            </Button>
            <Button kind="ghost" small icon="download" onPress={large(download)}>
              Download
            </Button>
          </Row>
        </Band>
      )}
    />
  )
}

export const openBucket = (bucket: string) => void iii.nav.push('bucket', { bucket })
