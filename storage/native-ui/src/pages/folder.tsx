/** The browser of files: a bucket in columns where there is room, or one folder with the details of a file beside it. */
import {
  type Bound,
  Column,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  IconButton,
  iii,
  List,
  ListDetail,
  ListRow,
  type NodeRef,
  Page,
  type PageRef,
  Row,
  Segmented,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { type Around, choose, fileMenu, findFile, folderMenu, newFolder, openFile, openFolder } from '../actions'
import type { Stored } from '../api'
import { FIND_KEY, filesTo, Header } from '../bring'
import { type Row as Entry, type Folder, type Order, useFolder } from '../folder'
import { nameOf } from '../kinds'
import { bucketOf, buckets, readBuckets } from '../latest'
import { problemOf, type Remedy } from '../problem'
import { isWide, Trouble } from '../ui'
import { ColumnsView } from './columns'
import { Beside } from './details'
import { Reading, Still } from './reading'

const ORDERS: readonly { id: Order; label: string }[] = [
  { id: 'name', label: 'Name' },
  { id: 'size', label: 'Size' },
  { id: 'date', label: 'Date' },
]

/** Columns or a list, as the person left it on this device; null until that is known, so nothing is read twice. */
const [asList, setAsList] = createSignal<boolean | null>(null)
let remembered = false
const remember = () => {
  if (remembered) return
  remembered = true
  void iii.storage
    .get('folders')
    .then((was) => setAsList(was === 'list'))
    .catch((why) => {
      setAsList(false)
      iii.reportError(why)
    })
}
const change = (list: boolean) => {
  setAsList(list)
  void iii.storage.set('folders', list ? 'list' : 'columns').catch(iii.reportError)
}

const same = (a?: Stored, b?: Stored) => a?.key === b?.key && a?.etag === b?.etag

/** One folder, its files' sizes and dates, and the details of one beside it. */
function ListView(props: { bucket: string; prefix: string; order: Order; onHere(folder: Folder): void }) {
  const bucket = props.bucket
  const prefix = props.prefix
  const folder = useFolder(bucket, prefix)
  props.onHere(folder)
  createEffect(() => folder.order() !== props.order && folder.sort(props.order))
  /** Until it is gone from the folder, whoever took it. */
  const picked = createMemo(
    () => {
      const key = folder.selected()
      return key === null ? undefined : folder.file(key)
    },
    undefined,
    { equals: same },
  )
  const around: Around = {
    taken: folder.taken,
    changed: () => void folder.read(),
    files: folder.files,
    details: (f) => folder.pick(f.key),
  }
  const press = (row: Entry) => {
    if (row.folder) return openFolder(bucket, row.key)
    const f = folder.file(row.key)
    if (!f) return
    if (isWide() && folder.selected() !== row.key) folder.pick(row.key)
    else openFile(f, around)
  }
  const menu = (row: Entry) => {
    if (row.folder) return void folderMenu(null, bucket, row.key)
    const f = folder.file(row.key)
    if (f) void fileMenu(null, f, around)
  }
  const act = (what: Remedy) => {
    if (what === 'again') void folder.read()
    else if (what === 'edit') void iii.nav.push('editor', { name: bucket }).then(folder.read)
    else iii.nav.popToRoot()
  }
  const end = (row: Bound<Entry>) => (
    <Row gap={16} align="center" visible={!picked()}>
      <Text role="small" tone="muted" text={row.size} width={72} align="end" />
      <Row width={88} justify="end">
        <Timestamp role="small" tone="muted" at={row.at} style="short" />
      </Row>
    </Row>
  )
  return (
    <Show
      when={!folder.failure()}
      fallback={<Trouble of={problemOf(folder.failure() ?? { code: '', message: '' }, bucket)} onDo={act} />}
    >
      <Show when={!folder.loading()} fallback={<Reading of={folder} name={nameOf(prefix || bucket)} />}>
        <ListDetail
          testTag="folder"
          listTitle={prefix ? nameOf(prefix) : bucket}
          listFill
          detailFullHeight
          showDetail={!!picked()}
          onDismiss={() => folder.pick(null)}
          list={
            <Column weight={1}>
              <List
                testTag="entries"
                weight={1}
                source={folder.rows}
                dividers
                onRefresh={() => void folder.read()}
                empty={<EmptyState testTag="empty" icon="folder-open" title="This folder is empty" />}
                templates={[
                  (row) => (
                    <ListRow
                      title={row.name}
                      icon={row.icon}
                      selected={row.selected}
                      filesTo={row.to}
                      onPress={press}
                      onLongPress={menu}
                      trailing={end(row)}
                    />
                  ),
                ]}
              />
              <Still of={folder} />
            </Column>
          }
          detail={
            <Show when={picked()}>
              {(f) => (
                <Beside
                  file={f()}
                  onOpen={(it) => openFile(it, around)}
                  onMenu={(at, it) => void fileMenu(at, it, around)}
                />
              )}
            </Show>
          }
        />
      </Show>
    </Show>
  )
}

export function FolderPage(props: { page: PageRef }) {
  remember()
  // A link opens a folder before any page asked for the buckets: whether this one is written to is in there.
  if (!buckets()) void readBuckets()
  const bucket = String(props.page.params.bucket)
  /** The folder that the page is about: in columns, the deepest one open. */
  const [prefix, setPrefix] = createSignal(String(props.page.params.prefix ?? ''))
  const [order, setOrder] = createSignal<Order>('name')
  let here: Folder | null = null
  let sorter: NodeRef | undefined
  const columns = () => isWide() && asList() === false
  const sort = () =>
    void choose(
      sorter ?? null,
      'Sort by',
      ORDERS.map((o) => ({ label: o.label, checked: order() === o.id, run: () => setOrder(o.id) })),
    )
  const make = () => {
    const folder = here
    if (folder) void newFolder(bucket, prefix(), { taken: folder.taken, changed: () => void folder.read() })
  }
  return (
    <Page
      title={prefix() ? nameOf(prefix()) : bucket}
      subtitle={prefix() ? `${bucket}/${prefix()}` : undefined}
      subtitleMono
      shortcuts={[FIND_KEY]}
      onShortcut={() => findFile(bucket)}
      filesTo={filesTo(bucket, prefix())}
      actions={
        <Row gap={4} align="center">
          <Header bucket={bucket} to={filesTo(bucket, prefix())} />
          <Segmented
            testTag="as"
            compact
            visible={isWide()}
            options={['Columns', 'List']}
            selected={asList() ? 1 : 0}
            onSelect={(i: number) => change(i === 1)}
          />
          <IconButton ref={sorter} testTag="sort" icon="arrow-down-up" label="Sort" onPress={sort} />
          <IconButton
            testTag="new-folder"
            icon="folder-plus"
            label="New folder"
            visible={!bucketOf(bucket)?.read_only}
            onPress={make}
          />
        </Row>
      }
    >
      <Show
        when={columns()}
        fallback={
          <Show when={(asList() !== null || !isWide()) && { prefix: prefix() }} keyed>
            {(at: { prefix: string }) => (
              <ListView
                bucket={bucket}
                prefix={at.prefix}
                order={order()}
                onHere={(folder) => {
                  here = folder
                }}
              />
            )}
          </Show>
        }
      >
        <ColumnsView
          bucket={bucket}
          prefix={prefix()}
          order={order()}
          onDeepest={(at, folder) => {
            here = folder
            setPrefix(at)
          }}
        />
      </Show>
    </Page>
  )
}
