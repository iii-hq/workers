import {
  Avatar,
  createList,
  createSignal,
  EmptyState,
  iii,
  List,
  ListRow,
  onCleanup,
  Page,
  Row,
  Show,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { plain } from '../../../ui/src/plain'
import type { Hit } from '../api'
import { call, say } from '../api'
import { LEAD } from '../parts'

interface Found {
  key: string
  conversation: string
  thread: string
  who: string
  title: string
  subtitle: string
  at: number
}

export function SearchPage() {
  const list = createList<Found>({ key: 'key' })
  const [query, setQuery] = createSignal('')
  const [state, setState] = createSignal<'idle' | 'asking' | 'done'>('idle')
  const [error, setError] = createSignal<string | null>(null)
  let turn = 0
  let wait: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(wait))
  const ask = async (words: string) => {
    const mine = ++turn
    if (!words.trim()) {
      list.set([])
      setState('idle')
      return
    }
    setState('asking')
    try {
      const { hits } = await call<{ hits: Hit[] }>('message::search', { query: words, limit: 50 })
      // An answer that comes after a later question is not for it.
      if (mine !== turn) return
      setError(null)
      list.set(
        hits.map(({ message: m, title, kind }) => ({
          key: m.id,
          conversation: m.conversation,
          thread: m.thread ?? m.id,
          who: m.person.display_name,
          title: plain(m.text) || m.files.map((f) => f.name).join(', '),
          subtitle: `${m.mine ? 'You' : m.person.display_name} · ${kind === 'direct' ? 'direct message' : `#${title}`}`,
          at: m.at,
        })),
      )
    } catch (e) {
      if (mine === turn) setError(say(e))
    } finally {
      if (mine === turn) setState('done')
    }
  }
  return (
    <Page
      testTag="search-page"
      title="Search"
      top={
        <Row padding={[8, 12]}>
          <TextField
            testTag="query"
            weight={1}
            autofocus
            clearable
            leadingIcon="search"
            keyboard="search"
            imeAction="search"
            placeholder="Words of a message"
            value={query()}
            onChange={(words) => {
              setQuery(words)
              clearTimeout(wait)
              wait = setTimeout(() => void ask(words), 200)
            }}
            onSubmit={(words) => void ask(words)}
          />
        </Row>
      }
    >
      <List
        testTag="hits"
        weight={1}
        source={list}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              titleLines={2}
              subtitle={row.subtitle}
              leading={<Avatar name={row.who} size={LEAD} />}
              trailing={<Timestamp at={row.at} style="short" role="small" tone="faint" />}
              onPress={(item: Found) =>
                void iii.nav.push('thread', { conversation: item.conversation, message: item.thread })
              }
            />
          ),
        ]}
        empty={
          <Show when={state() !== 'asking'}>
            <EmptyState
              icon="search"
              title={
                error() ? 'The search did not work' : state() === 'done' ? 'Nothing found' : 'Search your messages'
              }
              description={
                error() ??
                (state() === 'done'
                  ? 'Every word has to be in the message.'
                  : 'Private messages, too: this machine looks through its own copy.')
              }
            />
          </Show>
        }
      />
    </Page>
  )
}
