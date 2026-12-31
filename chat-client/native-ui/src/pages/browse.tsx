import {
  Avatar,
  Button,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  type IconName,
  iii,
  List,
  ListRow,
  on,
  onCleanup,
  Page,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import { lastWins } from '../../../ui/src/reads'
import type { Channel } from '../api'
import { act, call, say } from '../api'
import { LEAD } from '../parts'
import { conversations, online, open, outside, readLists, setOpen } from '../state'

interface Found {
  channels: Channel[]
  more: boolean
}

interface Line {
  key: string
  icon: IconName
  title: string
  subtitle: string
  at: number
  hasAt: boolean
  joins: boolean
  joining: boolean
  opens: boolean
}

const OLD = 'archived'
const about = (c: Channel) =>
  [`${c.people} ${c.people === 1 ? 'person' : 'people'}`, c.topic].filter(Boolean).join(' · ')

const line = (c: Channel, joining: string | null): Line => {
  const joins = !c.joined && !c.archived && !outside()
  return {
    key: c.id,
    icon: c.kind === 'private' ? 'lock' : 'hash',
    title: c.name,
    subtitle: about(c),
    at: c.at,
    hasAt: true,
    joins,
    joining: joining === c.id,
    opens: !joins,
  }
}

const oldLine = (count: number): Line => ({
  key: OLD,
  icon: 'archive',
  title: `${count} archived`,
  subtitle: '',
  at: 0,
  hasAt: false,
  joins: false,
  joining: false,
  opens: false,
})

/** The channels of the team, to find one and join it: first those one is not in. */
export function BrowsePage() {
  const page = usePage()
  const list = createList<Line>({ key: 'key' })
  const [query, setQuery] = createSignal('')
  const [found, setFound] = createSignal<Found | null>(null)
  const [error, setError] = createSignal<string | null>(null)
  const [old, setOld] = createSignal(false)
  const [joining, setJoining] = createSignal<string | null>(null)
  const browse = lastWins(() => call<Found>('conversation::browse', { query: query().trim() }))
  const ask = async () => {
    try {
      const answer = await browse()
      if (!answer) return
      setFound(answer)
      setError(null)
    } catch (e) {
      setError(say(e))
    }
  }
  let wait: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(wait))
  // Read again when anything in the list of conversations changes.
  createEffect(on(conversations, () => void ask()))
  // One that is joined here stays where it is: the next one would come under the finger.
  const out = new Set<string>()
  createEffect(() => {
    const all = found()?.channels ?? []
    for (const c of all) if (!c.joined) out.add(c.id)
    const here = all.filter((c) => !c.archived)
    const archived = all.filter((c) => c.archived)
    list.set([
      ...[...here.filter((c) => out.has(c.id)), ...here.filter((c) => !out.has(c.id))].map((c) => line(c, joining())),
      ...(archived.length ? [oldLine(archived.length)] : []),
      ...(old() ? archived.map((c) => line(c, joining())) : []),
    ])
  })
  const go = (id: string) => {
    setOpen(id)
    page.pop()
  }
  const join = async (id: string) => {
    if (joining() === id) return
    setJoining(id)
    await act(async () => {
      await call('conversation::join', { conversation: id })
      await readLists()
    })
    if (joining() === id) setJoining(null)
  }
  const create = async () => {
    const before = open()
    await iii.nav.push('channel')
    if (open() !== before) page.pop()
  }
  return (
    <Page
      testTag="browse"
      title="Browse channels"
      top={
        <Row padding={[8, 12]}>
          <TextField
            testTag="find-channel"
            weight={1}
            clearable
            leadingIcon="search"
            keyboard="search"
            imeAction="search"
            placeholder="Find a channel"
            value={query()}
            onChange={(words) => {
              setQuery(words)
              clearTimeout(wait)
              wait = setTimeout(() => void ask(), 200)
            }}
          />
        </Row>
      }
      bottom={
        <Row visible={!outside()} padding={[8, 12]}>
          <Button testTag="create-channel" icon="plus" onPress={() => void create()}>
            Create channel
          </Button>
        </Row>
      }
    >
      <List
        testTag="channels"
        weight={1}
        source={list}
        onRefresh={() => void ask()}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              leading={<Avatar name="" icon={row.icon} shape="rounded" size={LEAD} />}
              onPress={(item: Line) => (item.key === OLD ? setOld(!old()) : go(item.key))}
              trailing={
                <Row gap={8} align="center">
                  <Timestamp visible={row.hasAt} at={row.at} style="short" role="codeSmall" tone="faint" />
                  <Button
                    visible={row.joins}
                    loading={row.joining}
                    enabled={online()}
                    small
                    text="Join"
                    onPress={(item: Line) => void join(item.key)}
                  />
                  <Button visible={row.opens} small kind="ghost" text="Open" onPress={(item: Line) => go(item.key)} />
                </Row>
              }
            />
          ),
        ]}
        footer={
          <Text
            testTag="more-channels"
            role="small"
            tone="muted"
            padding={[12, 16]}
            visible={!!found()?.more}
            text="There are more. Search for the one you want."
          />
        }
        empty={
          <Show when={found() || error()} fallback={<Spinner padding={32} />}>
            <EmptyState
              testTag="no-channel"
              icon={error() ? 'triangle-alert' : 'hash'}
              title={error() ? 'The channels could not be read' : 'No channel is called that'}
              description={error() ?? 'Try fewer or other words, or make it.'}
              actions={
                <Button testTag="read-again" visible={!!error()} onPress={() => void ask()}>
                  Try again
                </Button>
              }
            />
          </Show>
        }
      />
    </Page>
  )
}
