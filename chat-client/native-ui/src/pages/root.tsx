import {
  Badge,
  Button,
  Column,
  createEffect,
  createList,
  createMemo,
  EmptyState,
  IconButton,
  iii,
  List,
  ListDetail,
  ListRow,
  onMount,
  Page,
  Row,
  Show,
  StatusPanel,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Conversation } from '../api'
import {
  conversations,
  machines,
  me,
  online,
  open,
  problem,
  recovery,
  refresh,
  setOpen,
  start,
  status,
  threads,
  unreadThreads,
  waiting,
} from '../state'
import { ConversationView } from './conversation'
import { Setup } from './setup'

interface Line {
  key: string
  /** 0: a conversation, 1: the name of a section. */
  kind: 0 | 1
  title: string
  subtitle: string
  icon: string
  at: number | null
  hasAt: boolean
  count: string
  hasCount: boolean
  hot: boolean
  selected: boolean
}

function line(c: Conversation, selected: boolean): Line {
  const who = c.last ? (c.last.mine ? 'You' : c.last.person.display_name) : ''
  const said = c.last?.text.replace(/\s+/g, ' ') ?? ''
  const fresh = c.member && !c.muted && c.unread > 0
  return {
    key: c.id,
    kind: 0,
    title: c.title,
    subtitle: said ? (c.kind === 'direct' && !c.last?.mine ? said : `${who}: ${said}`) : c.topic,
    icon: c.muted
      ? 'volume-x'
      : c.kind === 'open'
        ? 'hash'
        : c.kind === 'private'
          ? 'lock'
          : c.people.length > 2
            ? 'users'
            : 'message-circle',
    at: c.last?.at ?? null,
    hasAt: !!c.last,
    count: String(c.mentions || c.unread),
    hasCount: fresh,
    hot: fresh && c.mentions > 0,
    selected,
  }
}

const section = (title: string): Line => ({
  key: `section ${title}`,
  kind: 1,
  title,
  subtitle: '',
  icon: 'hash',
  at: null,
  hasAt: false,
  count: '',
  hasCount: false,
  hot: false,
  selected: false,
})

const THREADS = 'threads'
const threadsLine = (unread: number): Line => ({
  ...section('Threads'),
  key: THREADS,
  kind: 0,
  icon: 'message-square',
  count: String(unread),
  hasCount: unread > 0,
})

export function lines(all: readonly Conversation[], selected: string | null): Line[] {
  const here = all.filter((c) => !c.archived)
  const parts: [string, Conversation[]][] = [
    ['Channels', here.filter((c) => c.kind !== 'direct' && c.member)],
    ['Direct messages', here.filter((c) => c.kind === 'direct').sort((a, b) => b.at - a.at)],
    ['Other channels', here.filter((c) => c.kind === 'open' && !c.member)],
  ]
  return parts.flatMap(([title, of]) =>
    of.length ? [section(title), ...of.map((c) => line(c, c.id === selected))] : [],
  )
}

function Conversations() {
  const list = createList<Line>({ key: 'key', kind: 'kind' })
  createEffect(() =>
    list.set([...(threads().length > 0 ? [threadsLine(unreadThreads())] : []), ...lines(conversations(), open())]),
  )
  const cameIn = () => machines().filter((m) => m.new)
  return (
    <Column weight={1}>
      <Show when={waiting()[0]} keyed={false}>
        {(ask) => (
          <StatusPanel
            testTag="waiting"
            variant="warn"
            icon="laptop"
            headline={`${ask().name} asks to open your chat`}
            detail="Let it in only if it is yours."
            padding={[8, 12]}
            action={
              <Button testTag="see-machine" small kind="primary" onPress={() => void iii.nav.push('machines')}>
                Check it
              </Button>
            }
          />
        )}
      </Show>
      <Show when={cameIn().length > 0}>
        <StatusPanel
          testTag="came-in"
          variant="warn"
          icon="shield-check"
          headline={`${cameIn().length === 1 ? cameIn()[0].name : `${cameIn().length} machines`} came into your chat`}
          detail="It reads and writes as you. If it is not yours, remove it."
          padding={[8, 12]}
          action={
            <Button testTag="see-new-machine" small kind="primary" onPress={() => void iii.nav.push('machines')}>
              Check it
            </Button>
          }
        />
      </Show>
      <Show when={status()?.code_not_kept}>
        <StatusPanel
          testTag="code-not-kept"
          variant="warn"
          icon="key-round"
          headline="Your recovery code is not saved yet"
          detail="Without it, losing your machines loses your private messages."
          padding={[8, 12]}
          action={
            <Button testTag="see-code" small onPress={() => void iii.nav.push('machines')}>
              See it
            </Button>
          }
        />
      </Show>
      <List
        testTag="conversations"
        weight={1}
        source={list}
        onRefresh={() => void refresh()}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              icon={row.icon}
              selected={row.selected}
              onPress={(item: Line) => (item.key === THREADS ? void iii.nav.push('threads') : setOpen(item.key))}
              trailing={
                <Row gap={8} align="center">
                  <Timestamp visible={row.hasAt} at={row.at} style="short" role="micro" tone="muted" />
                  <Badge visible={row.hasCount} variant="accent" text={row.count} />
                </Row>
              }
            />
          ),
          (row) => <Text role="smallStrong" tone="secondary" padding={[14, 16, 6, 16]} text={row.title} />,
        ]}
        empty={<EmptyState icon="messages-square" title="No conversations yet" />}
      />
    </Column>
  )
}

export function RootPage() {
  onMount(start)
  const ready = createMemo(() => status()?.stage === 'ready' && !recovery())
  const add = async () => {
    const which = await iii.ui.actionMenu(null, {
      actions: [
        { label: 'New direct message', icon: 'message-circle' },
        { label: 'New channel', icon: 'hash' },
      ],
    })
    if (which === 0) void iii.nav.push('direct')
    if (which === 1) void iii.nav.push('channel')
  }
  return (
    <Page
      testTag="team-chat"
      title="Team chat"
      subtitle={ready() ? `${me()?.display_name}, from ${status()?.machine}` : null}
      actions={[
        <IconButton
          testTag="search"
          icon="search"
          label="Search"
          visible={ready()}
          onPress={() => void iii.nav.push('search')}
        />,
        <IconButton
          testTag="machines"
          icon="laptop"
          label="Your machines"
          visible={ready()}
          onPress={() => void iii.nav.push('machines')}
        />,
        <IconButton testTag="new" icon="plus" label="New conversation" visible={ready()} onPress={() => void add()} />,
      ]}
      top={
        <Show when={ready() && !online()}>
          <StatusPanel
            testTag="offline"
            variant="warn"
            icon="wifi-off"
            headline="Offline"
            detail="You can read and write; messages go out when the team's server is back."
            padding={[8, 12]}
          />
        </Show>
      }
    >
      <Show
        when={status() || !problem()}
        fallback={
          <EmptyState
            testTag="no-worker"
            icon="circle-alert"
            title="The chat does not answer"
            description={problem() ?? ''}
            actions={
              <Button testTag="retry" onPress={() => void refresh()}>
                Try again
              </Button>
            }
          />
        }
      >
        <Show when={ready()} fallback={<Setup />}>
          <ListDetail
            testTag="split"
            listTitle="Conversations"
            detailFullHeight
            showDetail={open() !== null}
            onDismiss={() => setOpen(null)}
            list={<Conversations />}
            detail={
              <Show when={open()} keyed>
                {(id: string) => <ConversationView id={id} />}
              </Show>
            }
            emptyDetail={<EmptyState icon="messages-square" title="Pick a conversation" />}
          />
        </Show>
      </Show>
    </Page>
  )
}
