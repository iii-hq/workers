/**
 * Files of the person's into a bucket. On a computer the app sends them itself, folders and big ones too, and goes on
 * when the page is left: a place says where files dropped on it go (`filesTo`), and the button opens the system's
 * choice of files. Where the app doesn't, there is neither.
 */
import { Button, IconButton, iii, type NodeRef, Show } from '@iii-dev/native-ui'
import { choose, findFile } from './actions'
import type { Bucket } from './api'
import { uriOf } from './files'
import { bucketOf, buckets } from './latest'
import { isWide } from './ui'

const takes = (b: Bucket | undefined) => !!b && !b.read_only && !b.error

/**
 * A folder that somebody's own tool made may have a part with no name, "." or "..", or a control character: no address
 * leads there (the app refuses it, and the worker writes no such key), so nothing offers to bring a file to it.
 */
const isPlace = (prefix: string) =>
  !prefix ||
  prefix
    .slice(0, -1)
    .split('/')
    // biome-ignore lint/suspicious/noControlCharactersInRegex: those are the characters it refuses.
    .every((part) => !/^(\.|%2e){0,2}$/i.test(part) && !/[\u0000-\u001f\u007f-\u009f]/.test(part))

/** Where files go that are brought to `prefix` of `bucket`; with no bucket, the app asks which. */
export function filesTo(bucket?: string, prefix = ''): string | undefined {
  if (!iii.env.sendsFiles) return undefined
  if (bucket === undefined) return buckets()?.some(takes) ? 'iii://storage/' : undefined
  return takes(bucketOf(bucket)) && isPlace(prefix) ? uriOf(bucket, prefix) : undefined
}

/** What a page's header has for finding and bringing files, in words where there is room. */
export const Header = (props: { bucket?: string; to: string | undefined }) => (
  <>
    <Show
      when={isWide()}
      fallback={<IconButton testTag="find" icon="search" label="Find a file" onPress={() => findFile(props.bucket)} />}
    >
      <Button testTag="find" small icon="search" onPress={() => findFile(props.bucket)}>
        Find a file
      </Button>
    </Show>
    <Bring to={props.to} />
  </>
)

/** "/" finds a file, from any page of files. */
export const FIND_KEY = { id: 'find', keys: '/', label: 'Find a file' }

function Bring(props: { to: string | undefined }) {
  let at: NodeRef | undefined
  const ask = (what: 'files' | 'folder') => () => iii.openUrl(`${props.to}?upload=${what}`)
  const press = () =>
    void choose(at ?? null, 'Bring', [
      { label: 'Files…', icon: 'file', run: ask('files') },
      { label: 'A folder…', icon: 'folder', run: ask('folder') },
    ]).catch(iii.reportError)
  return (
    <Show when={props.to}>
      <Show
        when={isWide()}
        fallback={<IconButton ref={at} testTag="bring" icon="upload" label="Bring a file" onPress={press} />}
      >
        <Button ref={at} testTag="bring" small icon="upload" onPress={press}>
          Bring a file
        </Button>
      </Show>
    </Show>
  )
}
