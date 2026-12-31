import {
  Avatar,
  Badge,
  type BadgeVariant,
  Button,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  EmptyState,
  For,
  Icon,
  IconButton,
  type IconName,
  iii,
  List,
  ListDetail,
  ListRow,
  type NodeRef,
  onMount,
  Page,
  Row,
  Show,
  Spinner,
  StatusPanel,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { calls, isNew, listed, rowsOf, type Stays, staying } from '../../../ui/src/lists'
import { type Conversation, inside, lockedWords, type Status, silent } from '../api'
import { useConversationMenu, useSectionMenu } from '../conversation-menu'
import { fold, listOptions, setListOptions } from '../list-options'
import { named } from '../names'
import { dot } from '../own'
import { firstName } from '../parts'
import {
  conversation,
  conversations,
  invitePeople,
  machines,
  me,
  online,
  open,
  outside,
  people,
  problem,
  read,
  recovery,
  refresh,
  sections,
  setOpen,
  start,
  status,
  waiting,
} from '../state'
import { VIEWS } from '../views'
import { textIn } from '../writing'
import { ConversationView } from './conversation'
import { OwnFace, OwnSheets } from './me'
import { Setup } from './setup'

/** The picture before a conversation, whose row has two lines. */
const FACE = 40

interface Line {
  key: string
  /** 0: a conversation, 1: the name of a part. */
  kind: 0 | 1
  title: string
  subtitle: string
  subtitleTone: Tone
  /** A person is their picture; anything else is an icon on a tile. */
  who: string
  icon: IconName | null
  shape: 'circle' | 'rounded'
  /** The dot of who is here now. */
  active: 'ok' | null
  at: number | null
  hasAt: boolean
  count: string
  countIcon: IconName | null
  countLook: BadgeVariant
  hasCount: boolean
  draft: boolean
  muted: boolean
  /** Their notices wait. */
  paused: boolean
  selected: boolean
  /** Of a part: whether its rows show. */
  chevron: IconName
}

const EMPTY: Line = {
  key: '',
  kind: 0,
  title: '',
  subtitle: '',
  subtitleTone: 'faint',
  who: '',
  icon: null,
  shape: 'rounded',
  active: null,
  at: null,
  hasAt: false,
  count: '',
  countIcon: null,
  countLook: 'default',
  hasCount: false,
  draft: false,
  muted: false,
  paused: false,
  selected: false,
  chevron: 'chevron-down',
}

function line(c: Conversation, selected: boolean): Line {
  const who = c.last ? (c.last.mine ? 'You' : firstName(c.last.person.display_name)) : ''
  const said = named(c.last?.text ?? '')
  const fresh = c.member && isNew(c)
  const called = calls(c)
  const alone = c.kind === 'direct' && c.people.length <= 2
  const name = alone ? c.people.find((p) => p.name !== me()?.name)?.name : undefined
  const person = name ? people().find((p) => p.name === name) : undefined
  return {
    ...EMPTY,
    key: c.id,
    title: person?.status?.emoji ? `${c.title}  ${person.status.emoji}` : c.title,
    subtitle: said ? (alone && !c.last?.mine ? said : `${who}: ${said}`) : c.topic,
    subtitleTone: fresh ? 'secondary' : 'faint',
    who: alone ? c.title : '',
    icon: alone ? null : c.kind === 'direct' ? 'users' : c.kind === 'private' ? 'lock' : 'hash',
    shape: c.kind === 'direct' ? 'circle' : 'rounded',
    active: person?.active ? dot(person) : null,
    at: c.last?.at ?? null,
    hasAt: !!c.last,
    count: String(called || c.unread),
    countIcon: called > 0 ? 'at-sign' : null,
    countLook: called > 0 ? 'accent' : 'default',
    hasCount: fresh,
    draft: !selected && (c.draft || textIn(c.id).trim() !== ''),
    muted: c.muted,
    paused: !!person?.paused,
    selected,
  }
}

const PART = 'part '
const part = (id: string, title: string, folded = false): Line => ({
  ...EMPTY,
  key: PART + id,
  kind: 1,
  title,
  chevron: folded ? 'chevron-right' : 'chevron-down',
})

const BROWSE = 'browse'
const browseLine = (more: number): Line => ({
  ...EMPTY,
  key: BROWSE,
  title: 'Browse channels',
  subtitle: more > 0 ? `${more} more to join` : 'All channels of the team',
  icon: 'list',
})

const LOCKED = 'locked'
/** What opens once this machine is let in: how much, and not with whom, which nobody told it. */
const lockedLines = (now: Status | null): Line[] =>
  now?.locked
    ? [
        part(LOCKED, 'Not open here yet'),
        { ...EMPTY, key: LOCKED, title: lockedWords(now), subtitle: 'Let this machine in first', icon: 'lock' },
      ]
    : []

/** The conversations as the person arranged them. Of the unread only, there is nothing else. */
function lines(stays: Stays): Line[] {
  const options = listOptions()
  const [all, selected] = [conversations(), open()]
  if (!read()) return []
  return listed(all, sections(), options, selected, stays.ids).flatMap((p) => {
    const folded = options.folded.includes(p.id)
    const browse = p.id === 'channels' && options.show === 'all' && !folded
    if (p.rows.length === 0 && !browse) return []
    return [
      part(p.id, p.title, folded),
      ...rowsOf(p, options.folded, selected).map((c) => line(c, c.id === selected)),
      ...(browse ? [browseLine(all.filter((c) => c.kind === 'open' && !c.member && !c.archived).length)] : []),
    ]
  })
}

/** The views, and what the list leaves out: as many lines as they need. */
function Strip() {
  const views = createMemo(() => VIEWS.filter((view) => view.when()))
  const only = () => listOptions().show === 'unread'
  return (
    <Show when={only() || views().length > 0}>
      <Row wrap gap={8} padding={[10, 12, 0, 12]}>
        <Show when={only()}>
          <Chip
            testTag="unread-only"
            selected
            icon="x"
            text="Unread only"
            onPress={() => setListOptions({ show: 'all' })}
          />
        </Show>
        <For each={views()}>
          {(view) => (
            <Chip
              testTag={`view-${view.id}`}
              icon={view.icon}
              text={view.count() > 0 ? `${view.label} ${view.count()}` : view.label}
              onPress={() => void iii.nav.push(view.id)}
            />
          )}
        </For>
      </Row>
    </Show>
  )
}

function Conversations(props: { onHold: (c: Conversation) => void; onHoldPart: (id: string) => void }) {
  const list = createList<Line>({ key: 'key', kind: 'kind' })
  // Of the unread only, what was read a moment ago stays until the person goes elsewhere.
  const stays = createMemo<Stays>((before) => staying(before, open(), conversations()), { at: null, ids: new Set() })
  createEffect(() => list.set([...lines(stays()), ...lockedLines(status())]))
  const press = (key: string) => {
    if (key.startsWith(PART)) fold(key.slice(PART.length))
    else if (key === BROWSE) void iii.nav.push(BROWSE)
    else if (key === LOCKED) void iii.nav.push('let-in')
    else setOpen(key)
  }
  const hold = (key: string) => {
    const c = conversation(key)
    if (c) props.onHold(c)
    else if (key.startsWith(PART)) props.onHoldPart(key.slice(PART.length))
  }
  // Only a machine that is in can take another one out.
  const cameIn = () => (outside() ? [] : machines().filter((m) => m.new))
  const Notices = () => (
    <Column gap={8} padding={[8, 12, 0, 12]}>
      <Show when={outside()}>
        <StatusPanel
          testTag="outside"
          variant="warn"
          icon="laptop"
          headline={status()?.pairing_code ? `Let this machine in: ${status()?.pairing_code}` : 'Let this machine in'}
          detail="Open Team chat on your other machine: it shows the same code."
          action={
            <Button testTag="let-in" small onPress={() => void iii.nav.push('let-in')}>
              Other ways
            </Button>
          }
        />
      </Show>
      <Show when={waiting()[0]} keyed={false}>
        {(ask) => (
          <StatusPanel
            testTag="waiting"
            variant="warn"
            icon="laptop"
            headline={`${ask().name} asks to open your chat`}
            detail="Let it in only if it is yours."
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
          action={
            <Button testTag="see-new-machine" small onPress={() => void iii.nav.push('machines')}>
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
          action={
            <Button testTag="see-code" small onPress={() => void iii.nav.push('machines')}>
              See it
            </Button>
          }
        />
      </Show>
    </Column>
  )
  return (
    <List
      testTag="conversations"
      weight={1}
      source={list}
      onRefresh={() => void refresh()}
      header={
        <Column>
          <Show when={outside() || waiting().length > 0 || cameIn().length > 0 || status()?.code_not_kept}>
            <Notices />
          </Show>
          <Strip />
        </Column>
      }
      templates={[
        (row) => (
          <ListRow
            title={row.title}
            subtitle={row.subtitle}
            subtitleTone={row.subtitleTone}
            selected={row.selected}
            onPress={(item: Line) => press(item.key)}
            onLongPress={(item: Line) => hold(item.key)}
            leading={<Avatar name={row.who} icon={row.icon} shape={row.shape} status={row.active} size={FACE} />}
            trailing={
              <Row gap={8} align="center">
                <Icon visible={row.draft} name="pencil" size={14} tone="faint" />
                <Icon visible={row.muted} name="volume-x" size={14} tone="faint" />
                <Icon visible={row.paused} name="moon" size={14} tone="faint" />
                <Badge visible={row.hasCount} variant={row.countLook} icon={row.countIcon} text={row.count} />
                <Timestamp visible={row.hasAt} at={row.at} style="short" role="small" tone="faint" />
              </Row>
            }
          />
        ),
        (row) => (
          <Row padding={[12, 14, 0, 0]} align="center">
            <Text
              role="micro"
              tone="muted"
              weight={1}
              maxLines={1}
              padding={[6, 0, 6, 16]}
              text={row.title}
              onPress={(item: Line) => press(item.key)}
              onLongPress={(item: Line) => hold(item.key)}
            />
            <Icon name={row.chevron} size={12} tone="faint" />
          </Row>
        ),
      ]}
      empty={
        <Show when={read()} fallback={<Spinner padding={32} />}>
          <Show
            when={listOptions().show === 'unread'}
            fallback={<EmptyState icon="messages-square" title="No conversations yet" />}
          >
            <EmptyState
              testTag="nothing-unread"
              icon="inbox"
              title="Nothing unread"
              actions={
                <Button testTag="show-all" onPress={() => setListOptions({ show: 'all' })}>
                  Show all
                </Button>
              }
            />
          </Show>
        </Show>
      }
    />
  )
}

/** What the list shows, and in which order: a press takes one, and it holds on this device. */
async function chooseOptions(anchor: NodeRef | null) {
  const { show, sort } = listOptions()
  const choices = [
    {
      label: 'All conversations',
      icon: 'messages-square' as const,
      checked: show === 'all',
      to: { show: 'all' } as const,
    },
    { label: 'Unread only', icon: 'inbox' as const, checked: show === 'unread', to: { show: 'unread' } as const },
    { label: 'Recent first', icon: 'clock' as const, checked: sort === 'recent', to: { sort: 'recent' } as const },
    { label: 'By name', icon: 'case-sensitive' as const, checked: sort === 'name', to: { sort: 'name' } as const },
  ]
  const which = await iii.ui.actionMenu(anchor, {
    title: 'List options',
    actions: choices.map(({ to: _, ...a }) => a),
  })
  if (which >= 0) setListOptions(choices[which].to)
}

export function RootPage() {
  onMount(start)
  const ready = createMemo(() => inside(status()) && !recovery())
  const writes = () => ready() && !outside()
  const { show, sheets } = useConversationMenu()
  const own = useSectionMenu()
  let plus: NodeRef | undefined
  let sliders: NodeRef | undefined
  const add = async () => {
    const which = await iii.ui.actionMenu(plus ?? null, {
      actions: [
        { label: 'New direct message', icon: 'message-circle' },
        { label: 'New channel', icon: 'hash' },
        { label: 'Invite people', icon: 'user-plus' },
      ],
    })
    if (which === 0) void iii.nav.push('direct')
    if (which === 1) void iii.nav.push('channel')
    if (which === 2) void invitePeople()
  }
  return (
    <Page
      testTag="team-chat"
      title="Team chat"
      subtitle={ready() ? `${me()?.display_name}, from ${status()?.machine}` : null}
      leading={<OwnFace visible={writes()} />}
      actions={[
        <IconButton
          testTag="search"
          icon="search"
          label="Search"
          visible={ready()}
          onPress={() => void iii.nav.push('search')}
        />,
        <IconButton
          testTag="list-options"
          ref={(node) => {
            sliders = node
          }}
          icon="sliders-horizontal"
          label="List options"
          visible={ready()}
          onPress={() => void chooseOptions(sliders ?? null)}
        />,
        <IconButton
          testTag="new"
          ref={(node) => {
            plus = node
          }}
          icon="plus"
          label="New conversation"
          visible={writes()}
          onPress={() => void add()}
        />,
      ]}
      top={
        <Show when={ready() && !online()}>
          <Column padding={[8, 12, 0, 12]}>
            <StatusPanel
              testTag="offline"
              variant="warn"
              icon="wifi-off"
              headline={silent() ?? 'Offline'}
              detail={
                silent()
                  ? 'What was open can still be read. It goes on by itself when the chat runs again.'
                  : outside()
                    ? "You read what this machine has; it can be let in when the team's server is back."
                    : "You can read and write; messages go out when the team's server is back."
              }
            />
          </Column>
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
            list={<Conversations onHold={(c) => void show(c)} onHoldPart={(id) => void own.show(id)} />}
            detail={
              <Show when={open()} keyed>
                {(id: string) => <ConversationView id={id} beside />}
              </Show>
            }
            emptyDetail={<EmptyState icon="messages-square" title="Pick a conversation" />}
          />
        </Show>
      </Show>
      {sheets()}
      {own.sheet()}
      <OwnSheets />
    </Page>
  )
}
