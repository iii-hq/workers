/**
 * The root page (design §8.1-§8.4, screens.md §5 and §7): the tabs, and the
 * open one or the screen of a new one over them (compact) or beside them
 * (wide). An iii app from before the grid gets the list of tabs instead, in
 * the arrangement of its own ListDetail.
 */

import {
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  IconButton,
  iii,
  ListDetail,
  type NodeRef,
  on,
  onCleanup,
  Page,
  Row,
  Show,
  Text,
} from '@iii-dev/native-ui'
import {
  LIFECYCLE,
  listen,
  type Navigated,
  type SessionStarted,
  type SessionStopped,
  type SessionUpdated,
} from '../api'
import { filmOf, followRecordings, readRecordings } from '../recordings'
import {
  closeNow,
  desk,
  draft,
  lifecycle,
  openNew,
  refresh,
  refreshSoon,
  rowsOf,
  select,
  selected,
  sessions,
  setDraft,
  since,
  tabs,
} from '../state'
import { ChromiumSetup, useChromium } from './chromium'
import { NewTab } from './new'
import { TabPage } from './tab'
import { Foot, Grid, ListError, Middle, NewTabButton, newTabMenu, RecordingsButton, TabList } from './tabs'

const PANEL = 'tabs-panel'

export function RootPage() {
  const chromium = useChromium(() => void refresh())
  const ready = createMemo(() => {
    const s = chromium.state()
    return s === 'ok' || s === 'unknown'
  })
  /** The grid is there, and the script arranges the window itself. */
  const grid = since(8)
  const wide = () => iii.env.windowClass === 'wide'
  const beside = () => grid && wide()
  const online = () => iii.env.online
  const open = () => selected() !== null || draft() !== null
  /** Whether the person wants the tabs beside a page; null until the device said. */
  const [wanted, setWanted] = createSignal<boolean | null>(null)
  let more: NodeRef | undefined

  if (grid) {
    iii.storage.get<boolean>(PANEL).then(
      (kept) => setWanted((now) => now ?? kept !== false),
      () => setWanted((now) => now ?? true),
    )
  }
  const panel = (show: boolean) => {
    setWanted(show)
    iii.storage.set(PANEL, show).catch(() => {})
  }

  // The rows follow the tabs and the selection, where a list draws them.
  if (!grid) createEffect(() => tabs.set(rowsOf(sessions(), selected(), (id) => filmOf(id) !== undefined)))

  // Live only while some page of the app is on screen: the four lifecycle
  // functions, unfiltered, then one read; visible again observes and reads again.
  createEffect(() => {
    if (!iii.env.visible || !ready()) return
    const offs = LIFECYCLE.map((fn) =>
      listen<SessionStarted | SessionStopped | SessionUpdated | Navigated>(fn, {}, (p) => lifecycle(fn, p)),
    )
    let bound = true
    onCleanup(() => {
      bound = false
      for (const off of offs) off()
    })
    void Promise.all(offs.map((off) => off.ready)).then(() => {
      if (bound) void refresh()
    })
  })

  // What is being recorded, by whomever, while somebody looks.
  createEffect(() => {
    if (iii.env.visible && ready()) onCleanup(followRecordings())
  })

  // Nobody looks any more: a tab that was closed doesn't wait for its Undo.
  createEffect(() => {
    if (!iii.env.visible) closeNow()
  })

  // Back online: what the bus said meanwhile is lost, read again.
  createEffect(
    on(
      () => iii.env.online,
      (now, before) => {
        if (!now || before !== false || !iii.env.visible) return
        refreshSoon(0)
        void readRecordings()
      },
    ),
  )

  const back = () => {
    if (draft()) setDraft(null)
    else select(null)
  }
  const toTabs = () => (beside() ? panel(!wanted()) : select(null))

  // Made once: it goes from over the tabs to beside them, and back, as the window does.
  const screen = (
    <Show when={!draft()} fallback={<NewTab />}>
      <Show
        when={selected()}
        keyed
        fallback={
          <Show when={beside()}>
            <Nothing />
          </Show>
        }
      >
        {(id: string) => <TabPage id={id} tabsHidden={() => beside() && wanted() === false} onTabs={toTabs} />}
      </Show>
    </Show>
  )

  const Panel = () => (
    <Column testTag="tabs-panel" width={desk() ? 248 : 300}>
      <Row height={52} gap={4} padding={[0, 8, 0, 16]}>
        <Text role="heading" weight={1} text="Browser" />
        <RecordingsButton />
        <NewTabButton />
        <Show when={open()}>
          <IconButton
            testTag="hide-tabs"
            icon={desk() ? 'panel-left-close' : 'panel-right-close'}
            label="Hide the tabs"
            onPress={() => panel(false)}
          />
        </Show>
      </Row>
      <Divider />
      <Grid panel cell={desk() ? 190 : 120} picture={desk() ? 104 : 136} />
    </Column>
  )
  // With nothing open there is nothing to make room for.
  const panelShown = () => wanted() !== null && (wanted() === true || !open())

  return (
    <Page
      testTag="browser"
      title="Browser"
      topBar={!(beside() && ready())}
      actions={
        <Show when={ready()}>
          <Show when={!grid}>
            <NewTabButton />
          </Show>
          <Show when={!beside()}>
            <RecordingsButton />
          </Show>
          <IconButton
            testTag="browser-menu"
            ref={(node) => {
              more = node
            }}
            icon="ellipsis-vertical"
            label="More"
            enabled={online()}
            onPress={() => void newTabMenu(more)}
          />
        </Show>
      }
      top={
        <Show when={ready() && !grid}>
          <ListError />
        </Show>
      }
      bottom={
        <Show when={ready() && grid && !wide()}>
          <Foot />
        </Show>
      }
    >
      <Show when={ready()} fallback={<ChromiumSetup chromium={chromium} />}>
        <ListDetail
          testTag="tabs-split"
          listTitle="Tabs"
          detailFullHeight
          {...(grid ? { listFill: true } : {})}
          showDetail={open() && !beside()}
          onDismiss={back}
          list={
            <Show when={grid} fallback={<TabList />}>
              <Show when={wide()} fallback={<Grid cell={150} picture={196} />}>
                <Row testTag="beside" weight={1} align="stretch">
                  <Show when={desk() && panelShown()}>
                    <Panel />
                    <Divider vertical />
                  </Show>
                  <Column weight={1}>{beside() ? screen : null}</Column>
                  <Show when={!desk() && panelShown()}>
                    <Divider vertical />
                    <Panel />
                  </Show>
                </Row>
              </Show>
            </Show>
          }
          detail={
            <Show when={grid} fallback={screen}>
              <Page testTag="over" topBar={false}>
                {beside() ? null : screen}
              </Page>
            </Show>
          }
          emptyDetail=<Nothing />
        />
      </Show>
    </Page>
  )
}

function Nothing() {
  return (
    <Middle>
      <EmptyState
        testTag="no-tab-open"
        icon="globe"
        title="No tab open"
        description="Pick a tab, or open a new one."
        actions={
          <Button testTag="open-new" icon="plus" enabled={iii.env.online} onPress={() => openNew()}>
            New tab
          </Button>
        }
      />
    </Middle>
  )
}
