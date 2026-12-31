/** The browser of files: a folder, with the details of a file beside it where there is room. */
import {
  type Bound,
  Button,
  Column,
  EmptyState,
  IconButton,
  Image,
  iii,
  List,
  ListDetail,
  ListRow,
  type NodeRef,
  Page,
  type PageRef,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import {
  type Around,
  choose,
  copyLink,
  download,
  fileMenu,
  folderMenu,
  newFolder,
  openFile,
  openFolder,
} from '../actions'
import { picture, type Stored } from '../api'
import { sizeOf } from '../files'
import { type Row as Entry, type Order, useFolder } from '../folder'
import { drawable, kindWords, nameOf } from '../kinds'
import { bucketOf } from '../latest'
import { problemOf, type Remedy } from '../problem'
import { isWide, Trouble } from '../ui'
import { grouped } from '../words'

/** What is known of a file, a line each. */
export function Details(props: { of: Stored }) {
  const f = () => props.of
  const line = (label: string, value: () => string, mono = false) => (
    <Row gap={12} align="start">
      <Text role="small" tone="muted" width={96}>
        {label}
      </Text>
      <Text role={mono ? 'codeSmall' : 'small'} weight={1} selectable>
        {value()}
      </Text>
    </Row>
  )
  return (
    <Column gap={10} padding={16} testTag="details">
      {line('Kind', () => kindWords(f().key, f().content_type))}
      {line('Size', () => (f().size < 1000 ? sizeOf(f().size) : `${sizeOf(f().size)} (${grouped(f().size)} bytes)`))}
      <Row gap={12}>
        <Text role="small" tone="muted" width={96}>
          Modified
        </Text>
        <Timestamp role="small" at={Date.parse(f().last_modified)} style="dateTime" />
      </Row>
      {line('Content type', () => f().content_type ?? 'Not set', true)}
      {line('ETag', () => f().etag.replace(/"/g, ''), true)}
      {line('Path', () => `${f().bucket}/${f().key}`, true)}
    </Column>
  )
}

function Beside(props: { file: Stored; onMenu(anchor: NodeRef | null): void }) {
  let more: NodeRef | undefined
  const f = () => props.file
  return (
    <Page
      title={nameOf(f().key)}
      testTag="beside"
      actions={
        <IconButton
          ref={more}
          icon="ellipsis"
          label="More"
          testTag="file-more"
          onPress={() => props.onMenu(more ?? null)}
        />
      }
    >
      <Column weight={1}>
        {/* Another file is another picture: the old one never stands for it. */}
        <Show when={drawable(f().key) && f().etag} keyed>
          {(_: string) => (
            <Image
              testTag="beside-picture"
              file={picture(f(), 640)}
              height={260}
              width={-1}
              onPress={() => openFile(f())}
            />
          )}
        </Show>
        <Details of={f()} />
        <Row gap={8} padding={16}>
          <Button kind="primary" testTag="open" onPress={() => openFile(f())}>
            Open
          </Button>
          <Button icon="link" testTag="copy" onPress={() => void copyLink(f().bucket, f().key)}>
            Copy link
          </Button>
          <Button icon="download" testTag="download" onPress={() => void download(f())}>
            Download
          </Button>
        </Row>
      </Column>
    </Page>
  )
}

const ORDERS: readonly { id: Order; label: string }[] = [
  { id: 'name', label: 'Name' },
  { id: 'size', label: 'Size' },
  { id: 'date', label: 'Date' },
]

export function FolderPage(props: { page: PageRef }) {
  const bucket = String(props.page.params.bucket)
  const prefix = String(props.page.params.prefix ?? '')
  const folder = useFolder(bucket, prefix)
  let sorter: NodeRef | undefined
  const picked = () => {
    const key = folder.selected()
    return key === null ? undefined : folder.file(key)
  }
  const around: Around = {
    taken: folder.taken,
    changed: () => {
      folder.pick(null)
      void folder.read()
    },
    details: (f) => folder.pick(f.key),
  }
  const press = (row: Entry) => {
    if (row.folder) return openFolder(bucket, row.key)
    const f = folder.file(row.key)
    if (!f) return
    if (isWide() && folder.selected() !== row.key) folder.pick(row.key)
    else openFile(f)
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
  const sort = () =>
    void choose(
      sorter ?? null,
      'Sort by',
      ORDERS.map((o) => ({ label: o.label, checked: folder.order() === o.id, run: () => folder.sort(o.id) })),
    )
  const writes = () => !bucketOf(bucket)?.read_only
  const end = (row: Bound<Entry>) => (
    <Row gap={16} align="center" visible={!picked()}>
      <Text role="small" tone="muted" text={row.size} width={72} align="end" />
      <Row width={56} justify="end">
        <Timestamp role="small" tone="muted" at={row.at} style="short" />
      </Row>
    </Row>
  )

  return (
    <Page
      title={prefix ? nameOf(prefix) : bucket}
      subtitle={prefix ? `${bucket}/${prefix}` : undefined}
      subtitleMono
      actions={
        <Row gap={4}>
          <IconButton ref={sorter} testTag="sort" icon="arrow-down-up" label="Sort" onPress={sort} />
          <IconButton
            testTag="new-folder"
            icon="folder-plus"
            label="New folder"
            visible={writes()}
            onPress={() => void newFolder(bucket, prefix, around)}
          />
        </Row>
      }
    >
      <Show
        when={!folder.failure()}
        fallback={<Trouble of={problemOf(folder.failure() ?? { code: '', message: '' }, bucket)} onDo={act} />}
      >
        <Show
          when={!folder.loading()}
          fallback={
            <Column weight={1} align="center" justify="center">
              <Spinner testTag="loading" />
            </Column>
          }
        >
          <ListDetail
            testTag="folder"
            listTitle={prefix ? nameOf(prefix) : bucket}
            listFill
            detailFullHeight
            showDetail={!!picked()}
            onDismiss={() => folder.pick(null)}
            list={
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
                      onPress={press}
                      onLongPress={menu}
                      trailing={end(row)}
                    />
                  ),
                ]}
              />
            }
            detail={
              <Show when={picked()}>
                {(f) => <Beside file={f()} onMenu={(at) => void fileMenu(at, f(), around)} />}
              </Show>
            }
          />
        </Show>
      </Show>
    </Page>
  )
}
