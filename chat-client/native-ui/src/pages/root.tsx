import {
  Avatar,
  Badge,
  type BadgeVariant,
  Button,
  Column,
  createEffect,
  createList,
  createMemo,
  EmptyState,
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
  StatusPanel,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { plain } from '../../../ui/src/plain'
import { type Conversation, inside, lockedWords, type Status } from '../api'
import { firstName, LEAD } from '../parts'
import {
  conversations,
  invitePeople,
  machines,
  me,
  online,
  open,
  outside,
  problem,
  recovery,
  refresh,
  setOpen,
  start,
  status,
  waiting,
} from '../state'
import { VIEWS, type View } from '../views'
import { textIn } from '../writing'
import { ConversationView } from './conversation'
import { Setup } from './setup'

interface Line {
  key: string
  /** 0: a conversation, 1: the name of a section. */
  kind: 0 | 1
  title: string
  subtitle: string
  subtitleTone: Tone
  /** A person is their picture; anything else is an icon on a tile. */
  who: string
  icon: IconName | null
  shape: 'circle' | 'rounded'
  at: number | null
  hasAt: boolean
  count: string
  countIcon: IconName | null
  countLook: BadgeVariant
  hasCount: boolean
  muted: boolean
  /** Something was begun in it. */
  draft: boolean
  selected: boolean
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
  at: null,
  hasAt: false,
  count: '',
  countIcon: null,
  countLook: 'default',
  hasCount: false,
  muted: false,
  draft: false,
  selected: false,
}

function line(c: Conversation, selected: boolean): Line {
  const who = c.last ? (c.last.mine ? 'You' : firstName(c.last.person.display_name)) : ''
  const said = plain(c.last?.text ?? '')
  const fresh = c.member && !c.muted && c.unread > 0
  const alone = c.kind === 'direct' && c.people.length <= 2
  return {
    ...EMPTY,
    key: c.id,
    title: c.title,
    subtitle: said ? (alone && !c.last?.mine ? said : `${who}: ${said}`) : c.topic,
    subtitleTone: fresh ? 'secondary' : 'faint',
    who: alone ? c.title : '',
    icon: alone ? null : c.kind === 'direct' ? 'users' : c.kind === 'private' ? 'lock' : 'hash',
    shape: c.kind === 'direct' ? 'circle' : 'rounded',
    at: c.last?.at ?? null,
    hasAt: !!c.last,
    count: String(c.mentions || c.unread),
    countIcon: c.mentions > 0 ? 'at-sign' : null,
    countLook: c.mentions > 0 ? 'accent' : 'default',
    hasCount: fresh,
    muted: c.muted,
    draft: !selected && (c.draft || textIn(c.id).trim() !== ''),
    selected,
  }
}

const section = (title: string): Line => ({ ...EMPTY, key: `section ${title}`, kind: 1, title })

const viewLine = (view: View): Line => ({
  ...EMPTY,
  key: view.id,
  title: view.label,
  icon: view.icon,
  count: String(view.count()),
  hasCount: view.count() > 0,
})

const LOCKED = 'locked'
/** What opens once this machine is let in: how much, and not with whom, which nobody told it. */
const lockedLines = (now: Status | null): Line[] =>
  now?.locked
    ? [
        section('Not open here yet'),
        { ...EMPTY, key: LOCKED, title: lockedWords(now), subtitle: 'Let this machine in first', icon: 'lock' },
      ]
    : []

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
    list.set([
      ...VIEWS.filter((view) => view.when()).map(viewLine),
      ...lines(conversations(), open()),
      ...lockedLines(status()),
    ]),
  )
  const press = (key: string) => {
    const view = VIEWS.find((v) => v.id === key)
    if (view) void iii.nav.push(view.id)
    else if (key === LOCKED) void iii.nav.push('let-in')
    else setOpen(key)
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
        <Show when={outside() || waiting().length > 0 || cameIn().length > 0 || status()?.code_not_kept}>
          <Notices />
        </Show>
      }
      templates={[
        (row) => (
          <ListRow
            title={row.title}
            subtitle={row.subtitle}
            subtitleTone={row.subtitleTone}
            selected={row.selected}
            onPress={(item: Line) => press(item.key)}
            leading={<Avatar name={row.who} icon={row.icon} shape={row.shape} size={LEAD} />}
            trailing={
              <Row gap={8} align="center">
                <Icon visible={row.draft} name="pencil" size={14} tone="faint" />
                <Icon visible={row.muted} name="volume-x" size={14} tone="faint" />
                <Badge visible={row.hasCount} variant={row.countLook} icon={row.countIcon} text={row.count} />
                <Timestamp visible={row.hasAt} at={row.at} style="short" role="small" tone="faint" />
              </Row>
            }
          />
        ),
        (row) => <Text role="micro" tone="muted" padding={[18, 16, 6, 16]} text={row.title} />,
      ]}
      empty={<EmptyState icon="messages-square" title="No conversations yet" />}
    />
  )
}

export function RootPage() {
  onMount(start)
  const ready = createMemo(() => inside(status()) && !recovery())
  const writes = () => ready() && !outside()
  let plus: NodeRef | undefined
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
          visible={writes()}
          onPress={() => void iii.nav.push('machines')}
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
              headline="Offline"
              detail={
                outside()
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
