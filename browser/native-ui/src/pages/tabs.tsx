/**
 * The tabs (screens.md §5, Phone-Tabs): who waits for the person first, then
 * each page as a small picture that moves, with who has it or its site. An
 * iii app from before the grid (catalogue 8) has them as a list.
 */

import {
  Badge,
  Box,
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  For,
  Icon,
  IconButton,
  Index,
  iii,
  List,
  ListRow,
  type NodeRef,
  onCleanup,
  type ParentProps,
  RemoteScreen,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusDot,
  StatusPanel,
  Text,
  Tiles,
} from '@iii-dev/native-ui'
import { displayUrl, hostOf, isBlank, isFault, tabTitle } from '../address'
import { browser, PREVIEW_WIRE } from '../api'
import { readable } from '../format'
import {
  closeTab,
  draft,
  incognito,
  listError,
  loaded,
  openNew,
  order,
  refresh,
  regular,
  select,
  selected,
  sessionOf,
  since,
  starting,
  type TabRow,
  tabs,
  waiting,
} from '../state'
import { nameOf, When } from './dock'

const online = () => iii.env.online

/** How the grid is drawn where it is. */
export interface GridProps {
  /** Beside the page, not instead of it. */
  panel?: boolean
  /** The least width of a cell, and how high its picture is, in dp. */
  cell: number
  picture: number
}

/** As many cells as one Tiles takes (limits.maxTiles). */
const CHUNK = 60
/** Cells made in one turn of the script. */
const AT_A_TIME = 20
/** Pictures at once where an iii app doesn't stop those out of sight (before catalogue 9). */
const AT_ONCE = 12

/** The page's top, as wide as the cell: a part this low is held back by its width alone. */
const TOP: [number, number, number, number] = [0, 0, 1, 0.05]

function usePull() {
  const [pulling, setPulling] = createSignal(false)
  return {
    pulling,
    pull: async () => {
      setPulling(true)
      await refresh()
      setPulling(false)
    },
  }
}

export function Grid(props: GridProps) {
  const { pulling, pull } = usePull()
  return (
    <Scroll
      testTag="tabs"
      weight={1}
      gap={14}
      padding={[14, props.panel ? 14 : 16]}
      refreshing={pulling()}
      onRefresh={() => void pull()}
    >
      <ListError />
      <For each={waiting()}>{(id) => <Waits id={id} picture={!props.panel} />}</For>
      <Cells ids={regular()} {...props} />
      <Show when={incognito().length > 0}>
        <Text testTag="incognito-label" role="small" tone="muted" text="Incognito" />
        <Cells ids={incognito()} {...props} />
      </Show>
      <Show when={order().length === 0}>
        <NoTabs />
      </Show>
    </Scroll>
  )
}

/** Cells of tabs, as many side by side as fit. */
function Cells(props: GridProps & { ids: string[] }) {
  // The first ones at once, the others a turn at a time: an iii app ends a script that takes 250 ms for one.
  const [room, setRoom] = createSignal(AT_A_TIME)
  createEffect(() => {
    if (props.ids.length <= room()) return
    const timer = setTimeout(() => setRoom((n) => n + AT_A_TIME), 0)
    onCleanup(() => clearTimeout(timer))
  })
  const chunks = createMemo(() => {
    const out: string[][] = []
    const ids = props.ids.slice(0, room())
    for (let i = 0; i < ids.length; i += CHUNK) out.push(ids.slice(i, i + CHUNK))
    return out
  })
  return (
    <Index each={chunks()}>
      {(ids, chunk) => (
        <Tiles testTag="cells" ids={ids()} gap={12} layouts={[{ rows: [{ each: ids(), min: props.cell }] }]}>
          <For each={ids()}>
            {(id, i) => <Cell id={id} height={props.picture} still={!since(9) && chunk * CHUNK + i() >= AT_ONCE} />}
          </For>
        </Tiles>
      )}
    </Index>
  )
}

const titleOf = (id: string): string => {
  const s = sessionOf(id)
  return tabTitle(s?.title, s?.url)
}

/** A tab's page as it is, small. Nothing of it is touched: what it is in is. */
export function Picture(props: { id: string; testTag: string; enabled?: boolean; fit?: boolean }) {
  return (
    <RemoteScreen
      testTag={props.testTag}
      width={-1}
      height={-1}
      session={props.id}
      wire={PREVIEW_WIRE}
      mode="view"
      enabled={props.enabled ?? true}
      region={props.fit ? undefined : TOP}
    />
  )
}

/**
 * In the middle of the room there is. The iii app on an iPad centres a child
 * in what the box holds and not in the box: the empty column holds all of it.
 */
export function Middle(props: ParentProps) {
  return (
    <Box weight={1} width={-1} height={-1} contentAlign="center">
      <Column width={-1} height={-1} />
      {props.children}
    </Box>
  )
}

/** The grid's pictures move while it is what is seen. */
const seen = () => iii.env.visible && (iii.env.windowClass === 'wide' || (selected() === null && draft() === null))

function Cell(props: { id: string; height: number; still: boolean }) {
  const s = () => sessionOf(props.id)
  const open = () => select(props.id)
  const blank = () => isBlank(s()?.url ?? '')
  return (
    <Column testTag={`tab:${props.id}`} gap={6} padding={[0, 0, 6, 0]}>
      <Card padding={[4, 4]} selected={selected() === props.id}>
        <Box height={props.height} contentAlign="topEnd">
          <Show
            when={!blank() && !props.still}
            fallback={
              <Middle>
                <Icon name="globe" size={28} tone="faint" />
              </Middle>
            }
          >
            <Picture id={props.id} testTag={`picture:${props.id}`} enabled={seen()} />
          </Show>
          {/* The picture takes a touch in some apps, and does nothing with it. */}
          <Text
            testTag={`open:${props.id}`}
            width={-1}
            height={-1}
            text=""
            a11yLabel={`Open ${titleOf(props.id)}`}
            onPress={open}
            onLongPress={() => void tabMenu(props.id)}
          />
          <IconButton
            testTag={`close:${props.id}`}
            icon="x"
            label={`Close ${titleOf(props.id)}`}
            size={28}
            active
            enabled={online()}
            onPress={() => void closeTab(props.id)}
          />
        </Box>
      </Card>
      <Column gap={2}>
        <Text
          testTag={`title:${props.id}`}
          maxLines={1}
          text={titleOf(props.id)}
          tone={s()?.active === false ? 'secondary' : 'default'}
          onPress={open}
        />
        <ProfileName id={props.id} />
        <Who id={props.id} />
      </Column>
    </Column>
  )
}

function ProfileName(props: { id: string }) {
  return (
    <Show when={sessionOf(props.id)?.profile}>
      <Text
        testTag={`profile:${props.id}`}
        role="small"
        tone="muted"
        maxLines={1}
        text={sessionOf(props.id)?.profile?.name ?? 'Removed profile'}
      />
    </Show>
  )
}

/** Who has the page, or that it sleeps, or its site. */
function Who(props: { id: string }) {
  const s = () => sessionOf(props.id)
  const asleep = () => s()?.active === false
  const holder = () => (asleep() ? null : (s()?.holder ?? null))
  const text = () => {
    const h = holder()
    if (asleep()) return 'Asleep'
    if (h) return h.kind === 'person' ? 'You have it' : nameOf(h)
    const url = s()?.url ?? ''
    return isFault(url) ? "Didn't load" : hostOf(url) || displayUrl(url)
  }
  return (
    <Row gap={6}>
      <Show when={asleep()}>
        <Icon name="moon" size={16} tone="muted" />
      </Show>
      <Show when={holder()}>
        <StatusDot tone="ok" />
      </Show>
      <Text testTag={`who:${props.id}`} weight={1} role="small" tone="muted" maxLines={1} text={text()} />
    </Row>
  )
}

/** A tab that can't go on without the person: before all others, with its button. */
export function Waits(props: { id: string; picture: boolean }) {
  const s = () => sessionOf(props.id)
  const asked = () => s()?.holder?.request ?? s()?.handoffs?.[0]
  const why = () =>
    asked() || s()?.holder?.kind === 'asked' ? `${nameOf(s()?.holder)} waits for you` : 'The page asks you something'
  // Since when a page's own question waits, nobody says.
  const at = () => asked()?.timestamp ?? (s()?.holder?.kind === 'asked' ? s()?.holder?.since : undefined)
  const open = () => select(props.id)
  /** It is what is open, beside this. */
  const here = () => selected() === props.id
  return (
    <Card
      testTag={`waits:${props.id}`}
      tone={since(3) ? 'attention' : undefined}
      selected={here()}
      padding={[12, 12]}
      onPress={open}
    >
      <Row gap={14} align="stretch">
        <Show when={props.picture}>
          <Box width={104} height={128}>
            <Picture id={props.id} testTag={`picture:${props.id}`} enabled={seen()} />
            <Text width={-1} height={-1} text="" onPress={open} />
          </Box>
        </Show>
        <Column weight={1} gap={10}>
          <Column gap={2}>
            <Text role="strong" maxLines={2} text={titleOf(props.id)} />
            <ProfileName id={props.id} />
            <Text testTag={`why:${props.id}`} role="small" tone="attention" maxLines={2} text={why()} />
            <Show when={at()}>{(ms: () => number) => <When testTag={`since:${props.id}`} at={ms()} ago />}</Show>
          </Column>
          <Show when={!here()}>
            <Button testTag={`open:${props.id}`} width={-1} kind="primary" onPress={open}>
              Open it
            </Button>
          </Show>
        </Column>
      </Row>
    </Card>
  )
}

export function ListError() {
  return (
    <Show when={listError()}>
      <StatusPanel
        testTag="list-error"
        variant="alert"
        headline="Couldn't read the tabs"
        detail={listError()}
        action={
          <Button testTag="list-retry" small enabled={online()} onPress={() => void refresh()}>
            Retry
          </Button>
        }
      />
    </Show>
  )
}

function NoTabs() {
  return (
    <Show when={loaded()} fallback={<Spinner testTag="tabs-loading" padding={24} />}>
      <EmptyState
        testTag="no-tabs"
        icon="globe"
        title="No tabs"
        description="Open a page in the engine's browser."
        actions={[
          <Button testTag="empty-new-tab" kind="primary" icon="plus" enabled={online()} onPress={() => openNew()}>
            New tab
          </Button>,
          <Button testTag="empty-new-incognito" icon="eye-off" enabled={online()} onPress={() => openNew(true)}>
            New incognito tab
          </Button>,
        ]}
      />
    </Show>
  )
}

/** The way to a new tab, under the grid. */
export function Foot() {
  return (
    <Row testTag="foot" gap={8} padding={[8, 16]}>
      <Chip
        testTag="search"
        weight={1}
        icon="search"
        text="Search or type an address"
        enabled={online()}
        onPress={() => openNew()}
      />
      <NewTabButton />
    </Row>
  )
}

/** Opens a new tab; held down, asks which kind. */
export function NewTabButton() {
  let plus: NodeRef | undefined
  return (
    <IconButton
      testTag="new-tab"
      ref={(node) => {
        plus = node
      }}
      icon="plus"
      label="New tab"
      enabled={online() && !starting()}
      onPress={() => openNew()}
      onLongPress={() => void newTabMenu(plus)}
    />
  )
}

export async function newTabMenu(anchor?: NodeRef): Promise<void> {
  // Profiles can be made and renamed in the console between visits.
  const profiles = await browser.ownProfiles()
  const choice = await iii.ui.actionMenu(anchor ?? null, {
    actions: [
      { label: 'New tab', icon: 'plus' },
      { label: 'New incognito tab', icon: 'eye-off' },
      ...profiles.map((p) => ({ label: `New tab in "${p.name}"`, icon: 'plus' })),
    ],
  })
  if (choice >= 0) openNew(choice === 1, profiles[choice - 2])
}

/** The tabs of an iii app that doesn't draw the grid: a list, with who waits over it. */
export function TabList() {
  const { pulling, pull } = usePull()
  const close = (item: TabRow) => void closeTab(item.key)
  const menu = (item: TabRow) => void tabMenu(item.key)
  return (
    <Column weight={1}>
      <Show when={waiting().length > 0}>
        <Column gap={8} padding={[8, 12]}>
          <For each={waiting().slice(0, 2)}>{(id) => <Waits id={id} picture={false} />}</For>
        </Column>
      </Show>
      <List
        testTag="tabs"
        weight={1}
        source={tabs}
        refreshing={pulling()}
        onRefresh={() => void pull()}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              subtitleMono
              icon={row.icon}
              selected={row.selected}
              onPress={(item: TabRow) => select(item.key)}
              onLongPress={menu}
              trailing={
                <IconButton testTag="tab-close" icon="x" label="Close tab" enabled={online()} onPress={close} />
              }
            />
          ),
          (row) => <Text role="micro" tone="muted" padding={[16, 16, 4, 16]} text={row.title} />,
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              subtitleMono
              icon={row.icon}
              tone="faint"
              selected={row.selected}
              onPress={(item: TabRow) => select(item.key)}
              onLongPress={menu}
              trailing={
                <Row gap={4}>
                  <Badge text="Asleep" />
                  <IconButton testTag="tab-close" icon="x" label="Close tab" enabled={online()} onPress={close} />
                </Row>
              }
            />
          ),
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              subtitleMono
              icon={row.icon}
              selected={row.selected}
              onPress={(item: TabRow) => select(item.key)}
              onLongPress={menu}
              trailing={
                <Row gap={4}>
                  <Badge text={row.badge} />
                  <IconButton testTag="tab-close" icon="x" label="Close tab" enabled={online()} onPress={close} />
                </Row>
              }
            />
          ),
        ]}
        empty={<NoTabs />}
      />
    </Column>
  )
}

/** The long press on a tab. */
async function tabMenu(id: string): Promise<void> {
  const url = sessionOf(id)?.url ?? ''
  const title = titleOf(id)
  const choice = await iii.ui.actionMenu(null, {
    title,
    subtitle: displayUrl(url) || undefined,
    actions: [
      { label: 'Open', icon: 'globe' },
      { label: 'Copy URL', icon: 'copy' },
      { label: 'Share URL', icon: 'share-2' },
      { label: 'Close tab', icon: 'x' },
    ],
  })
  // The tab may have stopped while the menu was open: nothing goes to a dead session.
  if (choice < 0 || !sessionOf(id)) return
  try {
    if (choice === 0) select(id)
    else if (choice === 1) {
      await iii.clipboard.writeText(url)
      iii.ui.toast('Copied the address')
    } else if (choice === 2) await iii.share({ text: url, title })
    else if (choice === 3) await closeTab(id)
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
  }
}
