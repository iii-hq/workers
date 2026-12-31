/**
 * What the Chat shows where a file was put in a bucket, whichever agent put it: the picture, the video, or the file by
 * its name, with how big it is and where, its link, and Open, which goes to it in Storage. All that one answer put is
 * one message.
 */
import {
  Band,
  Button,
  Column,
  createMemo,
  createSignal,
  defineMessage,
  For,
  Icon,
  Image,
  Index,
  iii,
  ListRow,
  onCleanup,
  Row,
  Show,
  Text,
  useMessage,
  Video,
} from '@iii-dev/native-ui'
import { detail, filesOf, nameOf, type Put, placeOf, putBy, sharedPlace, sizeOf, words } from './files'

/** Narrower than this there is room for one button beside the name. */
const WIDE = 420
/** The files drawn as pictures, and the rows of the others: the band says how many there are. */
const TILES = 4
const ROWS = 3

/** A file in parts, or a light copy of a picture; the message shows it before anybody touches it. */
const READ = 'storage::readForMessage'

/** The catalogue of this bundle's own pages; null in the one that has none. */
let pages: number | null = null
/** The bundle has Storage's pages, and `catalog` draws them. */
export const hasPages = (catalog: number) => {
  pages = catalog
}

/**
 * Where the file or the folder of a reference opens: the page of this bundle that shows it, or the iii app's own Storage
 * where there is none, as in an app that draws the message and not the pages.
 */
const open = (uri: string) => {
  const own = pages !== null && iii.env.catalog >= pages
  // A bucket alone has no slash after it.
  const at = own ? (placeOf(uri) ?? placeOf(`${uri}/`)) : null
  if (!at) return void iii.openUrl(uri).catch(iii.reportError)
  const { bucket, key } = at
  const [page, params] = !key
    ? (['bucket', { bucket }] as const)
    : key.endsWith('/')
      ? (['folder', { bucket, prefix: key }] as const)
      : (['file', { bucket, key }] as const)
  iii.nav.push(page, params).catch(iii.reportError)
}

/** A picture or a video, `edge` px of a picture being enough. `onGone`: it isn't the file that was put any more. */
function Media(props: { file: Put; height: number; edge: 640 | 1280; onGone(): void }) {
  // Read once: a file's bytes are the version that was put, by its etag.
  const { bucket, key, etag, kind, uri } = props.file
  const from = (more: object) => ({
    fn: READ,
    payload: { bucket, key, ...(etag ? { etag } : {}), ...more },
    ...(etag ? { key: etag } : {}),
  })
  const failed = (why: unknown) => {
    if (/OBJECT_NOT_FOUND|SOURCE_CHANGED/.test(String(why))) props.onGone()
  }
  return kind === 'video' ? (
    <Video src={from({})} label={nameOf(props.file)} height={props.height} onError={failed} />
  ) : (
    <Image
      file={from({ edge: props.edge })}
      fit="cover"
      anchor="top"
      width={-1}
      height={props.height}
      a11yLabel={nameOf(props.file)}
      onPress={() => open(uri)}
      onError={failed}
    />
  )
}

function Buttons(props: { uri: string; wide: boolean }) {
  const [copied, setCopied] = createSignal(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(timer))
  const copy = async () => {
    await iii.clipboard.writeText(props.uri)
    setCopied(true)
    clearTimeout(timer)
    timer = setTimeout(() => setCopied(false), 2000)
  }
  return (
    <Row gap={8}>
      <Show when={props.wide}>
        <Button icon="link" testTag="copy" onPress={copy}>
          {copied() ? 'Copied' : 'Copy link'}
        </Button>
      </Show>
      <Button kind="primary" testTag="open" onPress={() => open(props.uri)}>
        Open
      </Button>
    </Row>
  )
}

export const file = defineMessage({
  id: 'file',
  of: [
    'storage::putObject',
    'storage::uploadFinish',
    'storage::completeMultipartUpload',
    'storage::copyObject',
    'storage::moveObject',
  ],
  reads: [READ],
  // Its own: the pages need a newer one, and an app that can't draw them has this message all the same.
  catalog: 10,
  params: putBy,
  text: words,
  view: () => {
    const m = useMessage<typeof file>()
    const files = createMemo(() => filesOf(m.items()))
    const [gone, setGone] = createSignal<readonly string[]>([])
    const lose = (f: Put) => setGone([...gone(), f.uri])
    const one = () => files().length === 1
    /** Pictures and videos first, two in a row; with rows under them, one row of them is enough. */
    const media = createMemo(() => files().filter((f) => f.kind !== 'file' && !gone().includes(f.uri)))
    const plain = createMemo(() => (one() ? [] : files().filter((f) => !media().includes(f))))
    const tiles = createMemo(() => {
      const shown = media().slice(0, plain().length ? 2 : TILES)
      // Out of an odd number, the first has the whole width.
      const lead = shown.length % 2
      const rows = lead ? [shown.slice(0, 1)] : []
      for (let i = lead; i < shown.length; i += 2) rows.push(shown.slice(i, i + 2))
      return rows
    })
    const height = (across: number) => {
      const most = tiles().length > 1 ? 190 : across > 1 ? 240 : 300
      return Math.round(Math.min(most, (m.width() / across) * 0.625))
    }
    const wide = () => m.width() >= WIDE
    const uri = () => (one() ? files()[0].uri : sharedPlace(files())?.uri)
    return (
      <Column gap={0}>
        <Column gap={2}>
          {/* By their place, so that what is drawn stays as the next file comes. */}
          <Index each={tiles()}>
            {(row) => (
              <Row gap={2}>
                <For each={row()}>
                  {(f) => (
                    <Column weight={1}>
                      <Media
                        file={f}
                        height={height(row().length)}
                        edge={row().length > 1 ? 640 : 1280}
                        onGone={() => lose(f)}
                      />
                    </Column>
                  )}
                </For>
              </Row>
            )}
          </Index>
        </Column>
        <For each={plain().slice(0, ROWS)}>
          {(f) => (
            <ListRow
              title={nameOf(f)}
              subtitle={f.size === null ? f.bucket : sizeOf(f.size)}
              icon={f.kind === 'picture' ? 'image' : f.kind === 'video' ? 'film' : 'file'}
              onPress={() => open(f.uri)}
            />
          )}
        </For>
        <Band padding={14}>
          <Row gap={12} align="center">
            <Icon name="hard-drive" size={20} />
            <Column gap={2} weight={1}>
              <Text role="strong" maxLines={1} testTag="name">
                {one() ? nameOf(files()[0]) : `${files().length} files`}
              </Text>
              <Text role="small" maxLines={1} testTag="detail">
                {one() && gone().includes(files()[0].uri) ? 'Changed or removed since' : detail(files())}
              </Text>
            </Column>
            <Show when={uri()}>{(at) => <Buttons uri={at()} wide={wide()} />}</Show>
          </Row>
        </Band>
      </Column>
    )
  },
})
