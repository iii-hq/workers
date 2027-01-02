import {
  type Bound,
  Box,
  Button,
  Card,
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
  type JSX,
  List,
  ListDetail,
  ListRow,
  type NodeRef,
  onMount,
  Page,
  type Prop,
  Row,
  Show,
  Spacer,
  StatusPanel,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { calls, isNew, listed, rowsOf, type Stays, staying } from '../../../ui/src/lists'
import { type Conversation, inside, lockedWords, type Status, silent } from '../api'
import { useConversationMenu, useSectionMenu } from '../conversation-menu'
import { askDays, isToday } from '../days'
import { draws13, newIcon } from '../drawn'
import { fold, listOptions, setListOptions } from '../list-options'
import { named } from '../names'
import { dot } from '../own'
import {
  Between,
  Count,
  type Counted,
  counted,
  edge,
  firstName,
  firstPage,
  Head,
  hasHeads,
  isBeside,
  isComputer,
  isOpened,
  isWide,
  joined,
  Lead,
  LIST,
  Loading,
  type Look,
  lookOf,
  NO_LOOK,
  NotRead,
  otherOf,
} from '../parts'
import {
  aside,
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
import { OwnSheets, OwnTile, own } from './me'
import { Setup } from './setup'

/** The picture before a conversation: of a row with two lines on a phone, and of one line beside a conversation. */
const FACE = 40
const SMALL = 24
/** How tall a view is on a phone, and any row beside a conversation. */
const VIEW = 44
const DENSE = 36
/** A finger takes more than a pointer. */
const slim = () => (isWide() ? DENSE : VIEW)

type Room = [number, number, number, number]
/** What the name of a row of one line leaves free: before it the picture, after it what stands at the end. */
const roomFor = (end: number, height = slim()): Room => {
  const over = (height - 20) / 2
  return [over, end > 0 ? end + 18 : 10, over, 10 + SMALL + 11]
}

interface Line extends Look, Counted {
  key: string
  /** 0: a conversation on a phone, with its last words. 1: the name of a part. 2: a row of one line, on a wide window. */
  kind: 0 | 1 | 2
  title: string
  tone: Tone
  /** Something is new in it, or it is the one that is read. */
  weight: 'semibold' | 'medium'
  subtitle: string
  /** Of one line: a face, and an icon that stands without a tile. */
  hasFace: boolean
  glyph: IconName | null
  hasGlyph: boolean
  /** The dot of who is here now. */
  active: 'ok' | null
  at: number | null
  hasAt: boolean
  /** Today the time, before that how long ago. */
  atStyle: 'time' | 'short'
  /** Somebody named the person: what is counted are these. */
  called: boolean
  draft: boolean
  muted: boolean
  /** Their notices wait. */
  paused: boolean
  selected: boolean
  /** Around the title of a row of one line. */
  room: Room
  /** Of a part: its rows do not show. */
  folded: boolean
}

const EMPTY: Line = {
  ...NO_LOOK,
  ...counted(0),
  key: '',
  kind: 0,
  title: '',
  tone: 'default',
  weight: 'semibold',
  subtitle: '',
  hasFace: false,
  glyph: null,
  hasGlyph: false,
  active: null,
  at: null,
  hasAt: false,
  atStyle: 'short',
  called: false,
  draft: false,
  muted: false,
  paused: false,
  selected: false,
  room: roomFor(0),
  folded: false,
}

function line(c: Conversation, selected: boolean): Line {
  const wide = isBeside()
  const who = c.last ? (c.last.mine ? 'You' : firstName(c.last.person.display_name)) : ''
  const said = named(c.last?.text ?? '')
  const fresh = c.member && isNew(c)
  const called = calls(c)
  const other = otherOf(c)
  const person = people().find((p) => p.name === other?.name)
  const look = lookOf(c, wide ? SMALL : FACE)
  const draft = !selected && (c.draft || textIn(c.id).trim() !== '')
  // Each a picture of 14, and what keeps it off the next.
  const marks = [draft, c.muted, person?.paused, called].filter(Boolean).length * 20
  return {
    ...EMPTY,
    ...look,
    ...counted(fresh ? called || c.unread : 0, called ? 'for you' : 'unread'),
    shape: 'circle',
    key: c.id,
    kind: wide ? 2 : 0,
    title: person?.status?.emoji ? `${c.title}  ${person.status.emoji}` : c.title,
    tone: wide && !fresh && !selected ? 'muted' : 'default',
    weight: wide && !fresh && !selected ? 'medium' : 'semibold',
    subtitle: said ? (other && !c.last?.mine ? said : `${who}: ${said}`) : c.topic,
    hasFace: !!other,
    glyph: look.icon,
    hasGlyph: !other,
    active: person?.active ? dot(person) : null,
    at: c.last?.at ?? null,
    hasAt: !!c.last,
    atStyle: isToday(c.last?.at ?? 0) ? 'time' : 'short',
    called: fresh && called > 0,
    draft,
    muted: c.muted,
    paused: !!person?.paused,
    selected: wide && selected,
    room: roomFor(marks + (fresh ? 28 : 0)),
  }
}

const PART = 'part '
const part = (id: string, title: string, folded = false): Line => ({
  ...EMPTY,
  key: PART + id,
  kind: 1,
  title,
  folded,
})

/** A row that is no conversation: it leads somewhere. */
const other = (key: string, title: string, subtitle: string, icon: IconName): Line => ({
  ...EMPTY,
  key,
  kind: isBeside() ? 2 : 0,
  title,
  tone: isBeside() ? 'muted' : 'default',
  weight: isBeside() ? 'medium' : 'semibold',
  subtitle,
  shape: 'circle',
  icon,
  glyph: icon,
  hasGlyph: true,
})

const BROWSE = 'browse'
const browseLine = (more: number): Line =>
  other(
    BROWSE,
    'Browse channels',
    more > 0 ? `${more} more to join` : 'All channels of the team',
    newIcon('folder-search', 'folder'),
  )

const LOCKED = 'locked'
/** What opens once this machine is let in: how much, and not with whom, which nobody told it. */
const lockedLines = (now: Status | null): Line[] =>
  now?.locked
    ? [part(LOCKED, 'Not open here yet'), other(LOCKED, lockedWords(now), 'Let this machine in first', 'lock')]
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

/** Before the title of a row of one line: as wide for an icon as for a face. */
const Glyph = (props: { of: Prop<IconName>; visible?: Prop<boolean> }) => (
  <Box visible={props.visible ?? true} width={SMALL} height={SMALL} contentAlign="center">
    <Icon name={props.of} size={18} tone="muted" />
  </Box>
)

/**
 * A row of one line. An older app's own is never lower than 48: there the name goes over all of the row and takes the
 * presses.
 */
const Slim = <T,>(props: {
  testTag: string
  height: number
  title: Prop<string>
  tone: Prop<Tone>
  weight: Prop<Line['weight']>
  selected?: Prop<boolean>
  room: Prop<Room>
  /** What is heard of all that stands in it. */
  says?: string
  onPress: (item: T) => void
  onLongPress?: (item: T) => void
  /** Before the title, and at the end. */
  lead: JSX.Element
  end: JSX.Element
}) =>
  draws13() && isWide() ? (
    <ListRow
      testTag={props.testTag}
      compact
      title={props.title}
      tone={props.tone}
      titleWeight={props.weight}
      selected={props.selected ?? false}
      a11yLabel={props.says}
      leading={props.lead}
      trailing={props.end}
      onPress={props.onPress as () => void}
      onLongPress={props.onLongPress as (() => void) | undefined}
    />
  ) : (
    <Box height={props.height} padding={[0, 8]}>
      <Card visible={props.selected ?? false} selected width={-1} height={-1} />
      <Row width={-1} height={-1} gap={8} padding={[0, 10]} align="center">
        {props.lead}
        <Spacer weight={1} />
        {props.end}
      </Row>
      <Text
        testTag={props.testTag}
        width={-1}
        height={-1}
        role="strong"
        fontWeight={props.weight}
        maxLines={1}
        padding={props.room}
        tone={props.tone}
        text={props.title}
        a11yLabel={props.says}
        onPress={props.onPress as () => void}
        onLongPress={props.onLongPress as (() => void) | undefined}
      />
    </Box>
  )

/** Beside a conversation: something was begun in it, it is silent, its person takes no notices, somebody named one. */
const Marks = (props: { row: Bound<Line> }) => (
  <Row gap={6} align="center">
    <Icon visible={props.row.draft} name="pencil" size={14} tone="faint" />
    <Icon visible={props.row.muted} name="volume-x" size={14} tone="faint" />
    <Icon visible={props.row.paused} name="moon" size={14} tone="faint" />
    <Icon visible={props.row.called} name="at-sign" size={14} hue="teal" />
  </Row>
)

/** What is looked for across all conversations, and that the list leaves some out. */
const Views = () => (
  <Column gap={0} padding={[8, 0, 0, 0]}>
    <Show when={listOptions().show === 'unread'}>
      <Row padding={[0, 16, 8, 16]}>
        <Chip
          testTag="unread-only"
          selected
          icon="x"
          text="Unread only"
          onPress={() => setListOptions({ show: 'all' })}
        />
      </Row>
    </Show>
    <For each={VIEWS.filter((view) => view.when())}>
      {(view) => (
        <Slim
          testTag={`view-${view.id}`}
          height={slim()}
          title={view.label}
          tone={view.count() > 0 ? 'default' : 'muted'}
          weight={view.count() > 0 ? 'semibold' : 'medium'}
          says={joined(', ', view.label, view.count() > 0 && `${view.count()} ${view.counts}`)}
          room={roomFor(20)}
          onPress={() => void iii.nav.push(view.id)}
          lead={<Glyph of={view.icon()} />}
          end={<Count row={counted(view.count(), view.counts)} />}
        />
      )}
    </For>
  </Column>
)

function Conversations(props: { onHold: (c: Conversation) => void; onHoldPart: (id: string) => void }) {
  const list = createList<Line>({ key: 'key', kind: 'kind' })
  // Of the unread only, what was read a moment ago stays until the person goes elsewhere.
  const stays = createMemo<Stays>((before) => staying(before, open(), conversations()), { at: null, ids: new Set() })
  createEffect(() => list.set([...lines(stays()), ...lockedLines(status())]))
  createEffect(() => {
    if (conversations().length > 0 && iii.env.visible && !isBeside()) void askDays([])
  })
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
          <Show when={!edge()}>
            <Views />
          </Show>
        </Column>
      }
      templates={[
        (row) => (
          <ListRow
            testTag="conversation-row"
            height={60}
            padding={[0, 18]}
            title={row.title}
            titleWeight={row.weight}
            subtitle={row.subtitle}
            subtitleTone="muted"
            onPress={(item: Line) => press(item.key)}
            onLongPress={(item: Line) => hold(item.key)}
            leading={<Lead row={row} status={row.active} size={FACE} />}
            trailing={
              <Row gap={10} align="center">
                {/* On the line of the title, and the count in the middle of both. */}
                <Row height={36} gap={6} align="start">
                  <Marks row={row} />
                  <Timestamp
                    visible={row.hasAt}
                    at={row.at}
                    style={row.atStyle}
                    role="codeSmall"
                    tone="faint"
                    padding={[2, 0, 0, 0]}
                  />
                </Row>
                <Count row={row} />
              </Row>
            }
          />
        ),
        (row) => (
          <Row padding={[10, 18, 0, 0]} align="center">
            <Text
              testTag="part"
              role="micro"
              tone="muted"
              weight={1}
              maxLines={1}
              padding={[6, 0, 6, 18]}
              text={row.title}
              onPress={(item: Line) => press(item.key)}
              onLongPress={(item: Line) => hold(item.key)}
            />
            <Icon visible={row.folded} name="chevron-right" size={12} tone="faint" />
          </Row>
        ),
        (row) => (
          <Slim
            testTag="conversation-row"
            height={slim()}
            title={row.title}
            tone={row.tone}
            weight={row.weight}
            selected={row.selected}
            room={row.room}
            onPress={(item: Line) => press(item.key)}
            onLongPress={(item: Line) => hold(item.key)}
            lead={
              <Box>
                <Lead visible={row.hasFace} row={row} status={row.active} size={SMALL} />
                <Glyph visible={row.hasGlyph} of={row.glyph} />
              </Box>
            }
            end={
              <Row gap={8} align="center">
                <Marks row={row} />
                <Count row={row} />
              </Row>
            }
          />
        ),
      ]}
      empty={
        <Show when={read()} fallback={<Loading />}>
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

export function RootPage() {
  onMount(start)
  const ready = createMemo(() => inside(status()) && !recovery())
  const writes = () => ready() && !outside()
  const { show, sheets } = useConversationMenu()
  const parts = useSectionMenu()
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
  const words = () => (ready() ? `${me()?.display_name}, from ${status()?.machine}` : null)
  const Buttons = () => (
    <>
      <IconButton
        testTag="search"
        icon="search"
        label="Search"
        visible={ready()}
        onPress={() => void iii.nav.push('search')}
      />
      <IconButton
        testTag="new"
        ref={(node) => {
          plus = node
        }}
        icon={newIcon('square-pen', 'pencil')}
        label="New message"
        visible={writes()}
        onPress={() => void add()}
      />
    </>
  )
  /** Its own over the list, or the app's over all. */
  const hasHead = () => hasHeads() && ready()
  /** Over all of the page, but where that would push what stands at the bend off it. */
  const Offline = () => (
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
  )
  const Listed = () => (
    <>
      <Show when={edge()}>
        <Offline />
      </Show>
      <Show when={hasHead()}>
        <Head
          testTag="chat-title"
          title="Team chat"
          subtitle={words()}
          leading={<OwnTile visible />}
          onTitle={own}
          sides={[16, 8]}
        >
          <Buttons />
        </Head>
      </Show>
      <Conversations onHold={(c) => void show(c)} onHoldPart={(id) => void parts.show(id)} />
    </>
  )
  const Pick = () => <EmptyState weight={1} icon="messages-square" title="Pick a conversation" />
  /** Made once: as a phone is opened and closed it changes its place, with what is being said and written in it. */
  const talked = createMemo(() => {
    const id = open()
    return id ? <ConversationView id={id} beside list={Listed} /> : null
  })
  return (
    <Page
      testTag="team-chat"
      title="Team chat"
      subtitle={words()}
      topBar={!hasHead()}
      onPress={ready() ? own : undefined}
      leading={<OwnTile visible={ready() && !hasHead()} />}
      actions={
        <Show when={!hasHead()}>
          <Buttons />
        </Show>
      }
      top={
        <Show when={!edge()}>
          <Offline />
        </Show>
      }
    >
      <Show
        when={status() || !problem()}
        fallback={
          <NotRead
            testTag="no-worker"
            title="The chat does not answer"
            why={problem()}
            onAgain={() => void refresh()}
          />
        }
      >
        <Show when={ready()} fallback={<Setup />}>
          <Show
            when={isOpened()}
            fallback={
              <ListDetail
                testTag="split"
                listTitle="Conversations"
                listWidth={isComputer() ? LIST : null}
                detailFullHeight
                showDetail={open() !== null}
                onDismiss={() => setOpen(null)}
                list={<Listed />}
                detail={talked()}
                emptyDetail={<Pick />}
              />
            }
          >
            <Row testTag="pages" weight={1} gap={0} align="stretch">
              <Show when={!(open() && (edge() || aside()))}>
                <Column testTag="first-page" width={firstPage()} gap={0}>
                  <Listed />
                </Column>
                <Between />
              </Show>
              {talked() ?? <Pick />}
            </Row>
          </Show>
        </Show>
      </Show>
      {sheets()}
      {parts.sheet()}
      <OwnSheets />
    </Page>
  )
}
