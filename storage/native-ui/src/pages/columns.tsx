/**
 * A bucket in columns: a List for each folder on the way, side by side, and what is known of the file picked last.
 * A folder's column stays mounted while it is on the way, so going back reads nothing twice.
 */
import {
  Column,
  createEffect,
  createSignal,
  Divider,
  EmptyState,
  For,
  iii,
  List,
  ListRow,
  onCleanup,
  Row,
  Scroll,
  Show,
} from '@iii-dev/native-ui'
import { type Around, fileMenu, folderMenu, openFile } from '../actions'
import type { Stored } from '../api'
import { filesTo } from '../bring'
import { type Row as Entry, type Folder, type Order, useFolder } from '../folder'
import { nameOf, wayTo } from '../kinds'
import { problemOf, type Remedy } from '../problem'
import { Trouble } from '../ui'
import { Last } from './details'
import { Reading, Still } from './reading'

function Level(props: {
  bucket: string
  prefix: string
  order: Order
  /** The folder open beside it, or the file picked in it. */
  picked: string | null
  onHere(folder: Folder | null): void
  onPick(row: Entry, folder: Folder): void
  onMenu(row: Entry, folder: Folder): void
}) {
  const folder = useFolder(props.bucket, props.prefix)
  props.onHere(folder)
  onCleanup(() => props.onHere(null))
  createEffect(() => folder.order() !== props.order && folder.sort(props.order))
  createEffect(() => folder.pick(props.picked))
  const act = (what: Remedy) => {
    if (what === 'again') void folder.read()
    else if (what === 'edit') void iii.nav.push('editor', { name: props.bucket }).then(folder.read)
    else iii.nav.popToRoot()
  }
  return (
    <Row height={-1}>
      <Column width={280} height={-1} filesTo={filesTo(props.bucket, props.prefix)}>
        <Show
          when={!folder.failure()}
          fallback={<Trouble of={problemOf(folder.failure() ?? { code: '', message: '' }, props.bucket)} onDo={act} />}
        >
          <Show when={!folder.loading()} fallback={<Reading of={folder} name={nameOf(props.prefix || props.bucket)} />}>
            <List
              testTag={`column-${props.prefix}`}
              weight={1}
              source={folder.rows}
              onRefresh={() => void folder.read()}
              empty={<EmptyState testTag="empty" icon="folder-open" title="This folder is empty" />}
              templates={[
                (row) => (
                  <ListRow
                    title={row.name}
                    icon={row.icon}
                    selected={row.selected}
                    chevron={row.folder}
                    filesTo={row.to}
                    onPress={(it: Entry) => props.onPick(it, folder)}
                    onLongPress={(it: Entry) => props.onMenu(it, folder)}
                  />
                ),
              ]}
            />
            <Still of={folder} />
          </Show>
        </Show>
      </Column>
      <Divider vertical />
    </Row>
  )
}

export function ColumnsView(props: {
  bucket: string
  prefix: string
  order: Order
  /** The deepest folder open: what the page's title and "New folder" are about. */
  onDeepest(prefix: string, folder: Folder | null): void
}) {
  const [way, setWay] = createSignal(wayTo(props.prefix))
  const [file, setFile] = createSignal<Stored | null>(null)
  const open = new Map<string, Folder>()
  const tell = () => {
    const last = way()[way().length - 1]
    props.onDeepest(last, open.get(last) ?? null)
  }
  const around = (folder: Folder): Around => ({
    taken: folder.taken,
    changed: () => void folder.read(),
    files: folder.files,
    details: (f) => setFile(f),
  })
  const pick = (at: number, row: Entry, folder: Folder) => {
    if (row.folder) {
      setFile(null)
      setWay([...way().slice(0, at + 1), row.key])
      return
    }
    const f = folder.file(row.key)
    if (!f) return
    if (file()?.key === f.key) return openFile(f, around(folder))
    setWay(way().slice(0, at + 1))
    setFile(f)
  }
  const menu = (row: Entry, folder: Folder) => {
    if (row.folder) return void folderMenu(null, props.bucket, row.key)
    const f = folder.file(row.key)
    if (f) void fileMenu(null, f, around(folder))
  }
  const folderOfFile = () => open.get(way()[way().length - 1])
  createEffect(tell)
  // One that is gone from its folder, whoever took it, goes from beside it.
  createEffect(() => {
    const f = file()
    const folder = folderOfFile()
    if (f && folder && !folder.file(f.key)) setFile(null)
  })
  return (
    <Scroll axis="horizontal" weight={1} testTag="columns" snap="start" at={way().length - (file() ? 0 : 1)}>
      <For each={way()}>
        {(prefix, at) => (
          <Level
            bucket={props.bucket}
            prefix={prefix}
            order={props.order}
            picked={way()[at() + 1] ?? file()?.key ?? null}
            onHere={(folder) => {
              if (folder) open.set(prefix, folder)
              else open.delete(prefix)
              tell()
            }}
            onPick={(row, folder) => pick(at(), row, folder)}
            onMenu={menu}
          />
        )}
      </For>
      <Show when={file()}>
        {(f) => (
          <Last
            file={f()}
            onOpen={(it) => {
              const folder = folderOfFile()
              if (folder) openFile(it, around(folder))
            }}
            onMenu={(anchor, it) => {
              const folder = folderOfFile()
              if (folder) void fileMenu(anchor, it, around(folder))
            }}
          />
        )}
      </Show>
    </Scroll>
  )
}
