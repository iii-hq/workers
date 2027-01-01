/** The files and links of a conversation: a part of its details. */
import {
  Chip,
  Column,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  For,
  type JSX,
  List,
  onCleanup,
  Row,
  Scroll,
  TextField,
} from '@iii-dev/native-ui'
import type { FileKind, Sent, SentItem } from '../api'
import { hear } from '../api'
import { More, NoRows, paged } from '../paged'
import { type SentLine, SentRow, sentKey, sentLine } from '../sent'
import { place } from '../when'

const KINDS: { kind: FileKind | null; label: string }[] = [
  { kind: null, label: 'All' },
  { kind: 'images', label: 'Images' },
  { kind: 'documents', label: 'Documents' },
  { kind: 'links', label: 'Links' },
]

export function SentFiles(props: { conversation: string }): JSX.Element {
  const [typed, setTyped] = createSignal('')
  const [query, setQuery] = createSignal('')
  const [kind, setKind] = createSignal<FileKind | null>(null)
  let wait: ReturnType<typeof setTimeout> | undefined
  const found = paged<SentItem, Sent>(
    'file::list',
    () => ({ conversation: props.conversation, query: query(), ...place(), ...(kind() ? { kind: kind() } : {}) }),
    (a) => a.files,
    30,
  )
  const list = createList<SentLine>({ key: 'key' })
  createEffect(() => list.set((found.items() ?? []).map(sentLine)))
  // One more was sent, or one that is shown was deleted.
  onCleanup(
    hear((event) => {
      if (event.type !== 'messages' || event.conversation !== props.conversation) return
      const shown = new Set(found.items()?.map((it) => it.message))
      if (event.messages.some((m) => shown.has(m.id) || m.files.length > 0 || m.text.includes('http')))
        void found.again()
    }),
  )
  onCleanup(() => clearTimeout(wait))
  const filtered = () => query() !== '' || kind() !== null
  return (
    <Column weight={1} gap={0}>
      <Row padding={[8, 12]}>
        <TextField
          testTag="find-file"
          weight={1}
          clearable
          leadingIcon="search"
          keyboard="search"
          imeAction="search"
          placeholder="Find a file"
          value={typed()}
          onChange={(words) => {
            setTyped(words)
            clearTimeout(wait)
            wait = setTimeout(() => setQuery(words.trim()), 200)
          }}
        />
      </Row>
      <Scroll axis="horizontal" padding={[0, 12, 8, 12]}>
        <Row gap={8}>
          <For each={KINDS}>
            {(k) => (
              <Chip
                testTag={`kind ${k.label}`}
                text={k.label}
                selected={kind() === k.kind}
                onPress={() => setKind(k.kind)}
              />
            )}
          </For>
        </Row>
      </Scroll>
      <List
        testTag="files"
        weight={1}
        source={list}
        onRefresh={() => void found.again()}
        templates={[(row) => <SentRow row={row} find={(key) => found.items()?.find((it) => sentKey(it) === key)} />]}
        footer={<More of={found} />}
        empty={
          <NoRows of={found}>
            <EmptyState
              testTag="nothing"
              icon="file-text"
              title={filtered() ? 'Nothing found' : 'No files yet'}
              description={
                filtered() ? 'Try another name or kind.' : 'Files and links that are sent here show in this list.'
              }
            />
          </NoRows>
        }
      />
    </Column>
  )
}
