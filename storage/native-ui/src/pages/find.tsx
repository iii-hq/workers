/** "Find a file": by its name or a folder's, in every bucket or in the one the person came from. */
import {
  type Bound,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  FileFace,
  For,
  Icon,
  List,
  ListRow,
  Page,
  type PageRef,
  Row,
  Segmented,
  Show,
  Spinner,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { fileMenu, folderMenu, openFile, openFolder } from '../actions'
import { type Hit, type Look, useFind } from '../find'
import { folderOf } from '../kinds'
import { problemOf } from '../problem'
import { isWide, Notice, Trouble } from '../ui'
import { countOf, grouped } from '../words'

/** "acme-media", "acme-media and reports", "5 buckets". */
export const placesOf = (names: readonly string[]) =>
  names.length > 2 ? `${names.length} buckets` : names.join(' and ')

/** What was looked at, in one line; what couldn't be isn't in it. */
export function sumOf(looks: readonly Look[], looking: boolean): string {
  const files = looks.reduce((n, l) => n + l.looked, 0)
  if (looking) {
    const where = placesOf(looks.filter((l) => l.state === 'looking').map((l) => l.bucket))
    return files ? `Looking in ${where}, ${countOf(files)} so far` : `Looking in ${where}`
  }
  const ends = looks.filter((l) => l.state === 'done')
  // Enough was found for now: the rest is looked at as the person goes down.
  if (looks.some((l) => l.state === 'looking')) return `Looked at ${countOf(files)} so far`
  if (!ends.length) return files ? `Looked at ${countOf(files)}` : ''
  const all = ends.reduce((n, l) => n + l.looked, 0)
  return `Looked at ${all === 1 ? 'the only file' : `all ${countOf(all)}`} of ${placesOf(ends.map((l) => l.bucket))}`
}

export function FindPage(props: { page: PageRef }) {
  const from = props.page.params.bucket === undefined ? undefined : String(props.page.params.bucket)
  const [everywhere, setEverywhere] = createSignal(from === undefined)
  const find = useFind(() => (everywhere() ? undefined : from))
  const open = (h: Hit) => {
    const f = find.file(h)
    if (f) openFile(f, { changed: find.again })
    else openFolder(h.bucket, h.key)
  }
  const menu = (h: Hit) => {
    const f = find.file(h)
    if (!f) return void folderMenu(null, h.bucket, h.key)
    void fileMenu(null, f, {
      taken: (name) => find.hits.items().some((o) => o.bucket === h.bucket && o.key === folderOf(h.key) + name),
      changed: find.again,
    })
  }
  const stopped = createMemo(() => find.looks().filter((l) => l.state === 'rest' || l.state === 'failed'))
  const failed = () => find.looks().filter((l) => l.state === 'failed')
  const deeper = createMemo(() => find.looks().some((l) => l.deeper))
  const end = (row: Bound<Hit>) => (
    <Row gap={16} align="center" visible={isWide()}>
      <Text role="small" tone="muted" text={row.big} width={72} align="end" />
      <Row width={88} justify="end">
        <Timestamp role="small" tone="muted" at={row.at} style="short" />
      </Row>
    </Row>
  )
  const face = (row: Bound<Hit>) => (
    <FileFace
      name={row.name}
      mime={row.mime as never}
      size={row.size}
      file={row.file as never}
      pictures={row.pictures as never}
      width={52}
      height={40}
    />
  )
  return (
    <Page
      title="Find a file"
      testTag="find"
      top={
        <Column padding={[8, 16, 8, 16]} gap={8}>
          <Row gap={8} align="center">
            <TextField
              testTag="find-text"
              weight={1}
              autofocus
              clearable
              autocorrect={false}
              leadingIcon="search"
              placeholder="A name, or part of one"
              a11yLabel="Find a file by name"
              imeAction="search"
              value={find.text()}
              onChange={find.setText}
            />
            <Show when={from}>
              {(name) => (
                <Segmented
                  testTag="find-where"
                  compact
                  options={[name(), 'Everywhere']}
                  selected={everywhere() ? 1 : 0}
                  onSelect={(i: number) => setEverywhere(i === 1)}
                />
              )}
            </Show>
          </Row>
          <Show when={find.asked() && sumOf(find.looks(), find.looking())}>
            {(sum) => (
              <Row gap={8} align="center">
                <Show when={find.looking()}>
                  <Spinner size={14} />
                </Show>
                <Text testTag="find-sum" role="small" tone="secondary" text={sum()} />
              </Row>
            )}
          </Show>
        </Column>
      }
    >
      <Column weight={1}>
        <For each={stopped()}>
          {(l) => (
            <Notice
              tag={`stopped-${l.bucket}`}
              text={
                l.failure
                  ? `Couldn’t look ${l.looked ? 'through all of' : 'in'} ${l.bucket}. ${problemOf(l.failure, l.bucket).title}.`
                  : `${l.bucket} has more than the ${grouped(l.looked)} files looked at.`
              }
              act={{ label: l.failure ? 'Try again' : 'Keep looking', run: () => find.goOn(l.bucket) }}
            />
          )}
        </For>
        <Show when={deeper()}>
          <Notice tag="deeper" text={`Folders more than 64 deep are named “${find.asked()}” too, and aren’t listed.`} />
        </Show>
        <Show
          when={!find.failure()}
          fallback={
            <Trouble
              of={{
                ...problemOf(find.failure() ?? { code: '', message: '' }, ''),
                title: 'Couldn’t list buckets',
                remedies: ['again'],
              }}
              onDo={find.again}
            />
          }
        >
          <List
            testTag="found"
            weight={1}
            source={find.hits}
            dividers
            onEndReached={find.more}
            empty={
              <Show when={!find.looking() && find.asked() === find.text().trim()}>
                <Show
                  when={find.asked()}
                  fallback={
                    <EmptyState
                      testTag="find-how"
                      icon="search"
                      title="Find a file"
                      description="Type a part of its name. A folder’s name beside it narrows it down. What is inside a file isn’t looked at."
                    />
                  }
                >
                  <EmptyState
                    testTag="find-none"
                    icon="search"
                    title={`Nothing named “${find.asked()}”${stopped().length ? ' so far' : deeper() ? ' to list' : ''}`}
                    description={failed().length === find.looks().length ? 'No bucket could be read.' : undefined}
                  />
                </Show>
              </Show>
            }
            templates={[
              (row) => (
                <ListRow
                  leading={
                    <Row width={52} justify="center">
                      <Icon name="folder" size={20} tone="secondary" />
                    </Row>
                  }
                  title={row.name}
                  subtitle={row.where}
                  subtitleMono
                  chevron
                  onPress={open}
                  onLongPress={menu}
                />
              ),
              (row) => (
                <ListRow
                  leading={face(row)}
                  title={row.name}
                  subtitle={row.where}
                  subtitleMono
                  trailing={end(row)}
                  onPress={open}
                  onLongPress={menu}
                />
              ),
            ]}
          />
        </Show>
      </Column>
    </Page>
  )
}
