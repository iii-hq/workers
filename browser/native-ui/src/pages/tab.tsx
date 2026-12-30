/**
 * The open tab (design §8.2-§8.4; screens.md §7). The live page is a
 * RemoteScreen the host drives on its own (frames, gestures, the viewer
 * lease, the resize); the script gives it the tab and the wire, and owns the
 * bar, the line that says who has the page or what it waits for, the loading
 * bar and the menus. On what is touched the line and the bar lie over the
 * page's foot, in one card that goes small as the person reads on (the Dock).
 */

import {
  Box,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  IconButton,
  iii,
  type MenuAction,
  type NodeRef,
  on,
  onCleanup,
  onMount,
  Page,
  Progress,
  RemoteScreen,
  Show,
} from '@iii-dev/native-ui'
import { hostOf, isBlank, isSecure, isWebUrl, tabTitle } from '../address'
import {
  browser,
  EVENT,
  forSession,
  type HandoffRequested,
  type HandoffResolved,
  listen,
  type StepEvent,
  stepOf,
  WIRE,
} from '../api'
import { readable, stamp } from '../format'
import {
  answerHandoff,
  closeTab,
  currentStep,
  desk,
  framed,
  handoffOf,
  heardHandoff,
  heardSteps,
  history,
  hold,
  navigate,
  type OpenTab,
  openAt,
  openTab,
  readSteps,
  refresh,
  select,
  sessionOf,
  since,
  starting,
  taking,
} from '../state'
import { Bars } from './bars'
import { Line, nameOf, type Say, useSteps } from './dock'
import { Middle, Picture } from './tabs'

/** Why a tab stopped, in words (own entries only: a reason is the worker's text). */
const CLOSED = new Map<string, string>([
  ['crashed', 'it crashed'],
  ['expired', 'it expired'],
  ['idle', 'it was idle'],
  ['stopped', 'elsewhere'],
  ['closed', 'by its page'],
])

/** What of the page's foot is the bar's, in dp: the page ends above it. */
const FOOT = 64

/** The Dock's width where the page has more. */
const DOCK = 456
/** How wide the page's place is, as its last picture said. A wider Dock would push it over the tabs beside it. */
const [room, setRoom] = createSignal(0)

export interface TabPageProps {
  id: string
  /** The tabs beside it are put away. */
  tabsHidden: () => boolean
  onTabs: () => void
}

export function TabPage(props: TabPageProps) {
  const tab = openTab(props.id)
  const readOnly = () => sessionOf(tab.id)?.read_only === true
  const wide = () => iii.env.windowClass === 'wide'
  const online = () => iii.env.online
  /** The script draws the tab whole; else the page has a title bar of the iii app's. */
  const own = since(8)
  /** The Dock lies over the page: the iii app keeps its foot free, and says when a finger scrolls. */
  const over = since(9) && !desk()
  const [live, setLive] = createSignal(true)
  const [viewError, setViewError] = createSignal<string | null>(null)
  // It leaves the list before its page says that it was closed.
  const wasIncognito = sessionOf(tab.id)?.incognito === true
  let menuButton: NodeRef | undefined

  // A handoff is for the person looking at the tab: observed while it is on
  // screen, then one read for what was asked, or ended, before that.
  createEffect(() => {
    if (!iii.env.visible) return
    const source = forSession(tab.id)
    const offs = [
      listen<HandoffRequested>(EVENT.handoffRequested, source, (p) => {
        if (p.session_id !== tab.id || !p.handoff_id) return
        heardHandoff(tab, (queue) => (queue.some((h) => h.id === p.handoff_id) ? queue : [...queue, handoffOf(p)]))
      }),
      listen<HandoffResolved>(EVENT.handoffResolved, source, (p) => {
        if (p.session_id === tab.id) heardHandoff(tab, (queue) => queue.filter((h) => h.id !== p.handoff_id))
      }),
      listen<StepEvent>(EVENT.step, source, (p) => {
        const step = p.session_id === tab.id && stepOf(p.step)
        if (step) heardSteps(tab, [step])
      }),
    ]
    let bound = true
    onCleanup(() => {
      bound = false
      for (const off of offs) off()
    })
    void Promise.all(offs.map((off) => off.ready)).then(() => {
      if (!bound) return
      void refresh()
      // Without them the page is as good: a worker from before the steps has none.
      readSteps(tab).catch(() => {})
    })
  })

  // The zoom of an awake page (a waking one reloads at 100 %).
  onMount(() => {
    if (!tab.waking()) browser.zoom(tab.id, 'read').then(tab.setZoom, () => {})
  })

  const handoff = () => tab.handoffs()[0] ?? null
  // A request that takes another one's place, whoever ended that, must not be
  // answered unread by a tap meant for the first.
  // Only another front request counts, not every change of the queue behind it.
  const front = createMemo(() => handoff()?.id)
  let last: string | null = null
  let unread = false
  createEffect(() => {
    const id = front()
    if (!id || id === last) return
    unread = last !== null
    last = id
    if (!unread) return
    const timer = setTimeout(() => {
      unread = false
    }, 600)
    onCleanup(() => clearTimeout(timer))
  })
  const done = (id: string) => {
    if (unread) return
    void answerHandoff(tab, id)
  }

  // The live view stopped: the person can try again (enabled off, then on).
  const restartView = () => {
    setViewError(null)
    setLive(false)
    setTimeout(() => setLive(true), 100)
  }

  // Since when the page is only a picture of what it was; unknown for one opened without a connection.
  const [lost, setLost] = createSignal<number | undefined>()
  createEffect(
    on(online, (now, before) => {
      setLost(now || before === undefined ? undefined : Date.now())
    }),
  )

  const say = createMemo<Say | null>(() => {
    if (tab.closed()) return null
    // The iii app says itself that there is no connection, and tries again by itself.
    if (!online()) {
      return { tag: 'offline', icon: 'wifi-off', title: 'The page as it was', at: lost() }
    }
    const stopped = viewError()
    if (stopped) {
      return {
        tag: 'view-error',
        icon: 'circle-alert',
        tone: 'danger',
        title: 'The live view stopped',
        sub: stopped,
        button: { tag: 'view-retry', text: 'Retry', press: restartView },
      }
    }
    const e = tab.error()
    if (e) {
      return {
        tag: 'load-error',
        icon: 'circle-alert',
        tone: 'danger',
        title: `Couldn't load ${hostOf(e.url) || e.url}`,
        sub: e.detail,
        button: { tag: 'load-retry', text: 'Retry', press: () => void navigate(tab, e.url) },
        dismiss: () => tab.setError(null),
      }
    }
    const holder = sessionOf(tab.id)?.holder
    const h = handoff()
    if (h) {
      return {
        tag: 'handoff',
        icon: 'hand',
        tone: 'attention',
        title: h.instructions || `Finish the step on the page, then tap ${h.label}.`,
        sub: `${nameOf(holder)} waits for you`,
        asks: true,
        button: { tag: 'handoff-done', text: h.label, press: () => done(h.id) },
      }
    }
    if (own && tab.waking()) {
      return {
        tag: 'waking',
        icon: 'moon',
        title: 'Waking this page',
        sub: tab.lastUsed ? 'Last used' : 'This is its last picture',
        at: tab.lastUsed,
      }
    }
    if (holder?.kind === 'person') {
      return {
        tag: 'mine',
        icon: 'hand',
        title: 'You have the page',
        sub: 'Agents wait until you give it back',
        button: { tag: 'give-back', text: 'Give it back', loading: taking(), press: () => void hold(tab, false) },
      }
    }
    if (holder?.kind !== 'agent') return null
    const step = currentStep(tab)
    return {
      tag: 'agent',
      icon: !step ? 'bot' : step.ended === null ? null : step.ok === false ? 'circle-alert' : 'circle-check',
      tone: step?.ok === false ? 'warning' : step ? 'success' : 'secondary',
      title: step?.text || 'Using this page',
      sub: nameOf(holder),
      button: readOnly()
        ? undefined
        : { tag: 'take-over', text: 'Take over', loading: taking(), press: () => void hold(tab, true) },
    }
  })
  const steps = useSteps(say, tab)

  // The Dock goes small as the person reads on, and comes back as they go up, or as another page opens.
  const [reading, setReading] = createSignal(false)
  createEffect(on(tab.url, () => setReading(false), { defer: true }))
  /**
   * The page asks something of its own. The iii app keeps a question that was
   * put aside right over the small Dock, where the open one would hide it: the
   * Dock is small meanwhile, unless the person opens it.
   */
  const asked = createMemo(() => (sessionOf(tab.id)?.asks ?? 0) > 0)
  createEffect(
    on(asked, (now, before) => {
      if (now || before) setReading(now)
      if (now) steps.close()
    }),
  )
  // A request or a fault stays in view.
  const stays = () => {
    const s = say()
    return !asked() && s !== null && (s.asks || ['load-error', 'view-error', 'offline'].includes(s.tag))
  }
  const small = () => reading() && !stays() && !tab.editing() && !tab.find()
  const drag = (way: string) => {
    const up = way === 'up' || asked()
    setReading(up)
    if (up) steps.close()
  }

  const zoom = async (action: 'in' | 'out' | 'reset') => {
    try {
      tab.setZoom(await browser.zoom(tab.id, action))
    } catch (err) {
      iii.ui.toast(readable(err), 'error')
    }
  }

  const screenshot = async () => {
    const shot = await browser.screenshot(tab.id)
    const image = shot?.content?.find((c) => c.type === 'image')
    const data = image && 'data' in image ? image.data : undefined
    if (!data) throw new Error('No image came back')
    const mime = (image && 'mime' in image && image.mime) || 'image/png'
    const file = {
      data,
      mime,
      filename: `screenshot-${hostOf(tab.url()).replace(/[^a-z0-9.-]+/g, '-') || 'page'}-${stamp(Date.now())}.${mime.includes('jpeg') ? 'jpg' : 'png'}`,
    }
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      title: 'Screenshot',
      actions: [
        { label: 'Share', icon: 'share-2' },
        { label: 'Save to Downloads', icon: 'download' },
      ],
    })
    if (choice === 0) await iii.share(file)
    else if (choice === 1) {
      const saved = await iii.saveFile(file)
      iii.ui.toast(`Saved to ${saved.path}`, 'success')
    }
  }

  const clearSiteData = async () => {
    const host = hostOf(tab.url()) || 'this site'
    const ok = await iii.ui.confirm({
      title: `Clear data for ${host}?`,
      message: 'Cookies, cache and storage of this site.',
      confirm: 'Clear',
      destructive: true,
    })
    if (!ok) return
    const cleared = await browser.clearData(tab.id)
    iii.ui.toast(cleared.length ? `Cleared ${cleared.join(', ')}` : 'Nothing to clear for this site')
    await history(tab, 'reload')
  }

  const devtools = (page: 'console' | 'network') => iii.nav.push(page, { session: tab.id })

  const visits = async () => {
    const picked = await iii.nav.push<{ url: string }>('history', { session: tab.id })
    if (picked && typeof picked.url === 'string') await navigate(tab, picked.url)
  }

  const copyUrl = async () => {
    await iii.clipboard.writeText(tab.url())
    iii.ui.toast('Copied the address')
  }

  const openOutside = async () => {
    if (!isWebUrl(tab.url())) iii.ui.toast("This page can't open outside the engine's browser")
    else await iii.openUrl(tab.url())
  }

  const kind = !own ? 'classic' : desk() ? 'desk' : 'dock'

  const menu = async () => {
    const items: [MenuAction, () => unknown][] = [
      // What the bar has no room for.
      ...(kind === 'dock'
        ? ([
            [{ label: 'Forward', icon: 'arrow-right' }, () => history(tab, 'forward')],
            [{ label: 'Reload', icon: 'refresh-cw' }, () => history(tab, 'reload')],
            ...(readOnly() ? [] : [[{ label: 'Type into the page', icon: 'keyboard' }, () => tab.setKeyboard(true)]]),
          ] as [MenuAction, () => unknown][])
        : []),
      [{ label: 'Find in page', icon: 'search' }, () => tab.setFind(tab.find() ?? { query: '', count: 0, index: 0 })],
      [{ label: 'Zoom in', icon: 'zoom-in' }, () => zoom('in')],
      [{ label: 'Zoom out', icon: 'zoom-out' }, () => zoom('out')],
      [{ label: 'Actual size', hint: `${tab.zoom()}%` }, () => zoom('reset')],
      [{ label: 'Screenshot', icon: 'camera' }, screenshot],
      [{ label: 'Console', icon: 'terminal' }, () => devtools('console')],
      [{ label: 'Network', icon: 'network' }, () => devtools('network')],
      [{ label: 'History', icon: 'history' }, visits],
      [{ label: 'Copy URL', icon: 'copy' }, copyUrl],
      [{ label: 'Share URL', icon: 'share-2' }, () => iii.share({ text: tab.url(), title: title() })],
      [{ label: 'Open in browser', icon: 'external-link' }, openOutside],
      [{ label: 'Clear site data…', icon: 'trash', destructive: true }, clearSiteData],
      [{ label: 'Close tab', icon: 'x' }, () => closeTab(tab.id)],
    ]
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      title: title(),
      subtitle: hostOf(tab.url()) || undefined,
      actions: items.map(([action]) => action),
    })
    await run(tab, items[choice]?.[1])
  }

  // A long press on the page, at (x, y) in page coordinates.
  const pageMenu = async (x: unknown, y: unknown) => {
    // Clicks need a point on the page; without one, only the address is offered.
    const px = typeof x === 'number' && Number.isFinite(x) ? x : null
    const py = typeof y === 'number' && Number.isFinite(y) ? y : null
    const items: [MenuAction, () => unknown][] =
      readOnly() || px === null || py === null
        ? [[{ label: 'Copy page URL', icon: 'copy' }, copyUrl]]
        : [
            [{ label: 'Right-click here', icon: 'mouse-pointer-click' }, () => browser.click(tab.id, px, py, 'right')],
            [
              { label: 'Type here', icon: 'type' },
              async () => {
                await browser.click(tab.id, px, py, 'left')
                tab.setKeyboard(true)
              },
            ],
            [{ label: 'Copy page URL', icon: 'copy' }, copyUrl],
          ]
    const choice = await iii.ui.actionMenu(null, { actions: items.map(([action]) => action) })
    await run(tab, items[choice]?.[1])
  }

  const title = () => tabTitle(tab.title(), tab.url())
  const closedTitle = () => {
    const why = CLOSED.get(tab.closed() ?? '')
    return why ? `This tab was closed (${why})` : 'This tab was closed'
  }

  // Created once: the page moves this node between its top and its foot.
  const bars = (
    <Bars
      tab={tab}
      kind={kind}
      away={!over && !desk() && !wide() && tab.keyboard()}
      onMenu={
        own
          ? (anchor) => {
              menuButton = anchor
              void menu()
            }
          : undefined
      }
      onTabs={kind === 'dock' || props.tabsHidden() ? props.onTabs : undefined}
    />
  )
  const line = () => (
    <Show when={say()}>
      {(s: () => Say) => (
        <Line tab={tab} say={s()} flat={wide() && !over} open={steps.open()} onToggle={steps.toggle} />
      )}
    </Show>
  )
  const loading = <Progress testTag="loading" visible={tab.loading() && !tab.closed()} tone="accent" />

  const view = () => (
    <RemoteScreen
      testTag="screen"
      weight={own ? undefined : 1}
      width={own ? -1 : undefined}
      height={own ? -1 : undefined}
      session={tab.id}
      wire={WIRE}
      mobile
      mode={readOnly() ? 'view' : 'interact'}
      enabled={live()}
      keyboard={tab.keyboard()}
      placeholder={tab.waking() ? 'Waking the tab…' : 'Loading…'}
      onReady={() => {
        tab.setWaking(false)
        setViewError(null)
      }}
      onFrame={(width: number, _height: number, modeChanged?: unknown) => {
        // A page that is only looked at keeps a width of its own.
        if (!readOnly()) setRoom(width)
        framed(tab, width, modeChanged)
      }}
      onError={(message: string) => setViewError(message || 'The page stopped streaming.')}
      onKeyboard={(open: boolean) => tab.setKeyboard(open === true)}
      onLongPress={(x: number, y: number) => void pageMenu(x, y)}
      {...(over ? { foot: FOOT, onDrag: drag } : {})}
    />
  )
  /** A page that wakes shows how it was, until it is there. */
  const lastPicture = () => (
    <Show when={tab.waking()}>
      <Picture id={tab.id} testTag="last-picture" fit />
    </Show>
  )

  /** A request and a fault are seen from afar. */
  const edge = () => {
    const tone = say()?.tone
    return tone === 'attention' || tone === 'danger' ? tone : 'default'
  }
  const Dock = () => (
    <Show
      when={!small()}
      fallback={
        <Column padding={[0, 0, 6, 0]}>
          <Button
            testTag="dock-small"
            small
            icon={isSecure(tab.url()) ? 'lock' : 'globe'}
            onPress={() => setReading(false)}
          >
            {hostOf(tab.url()) || 'New tab'}
          </Button>
        </Column>
      }
    >
      <Column testTag="dock" width={wide() && room() > DOCK ? DOCK : -1} padding={[0, 8, 8, 8]}>
        {/* Pressed between its buttons it does what its line does: the page under it hears nothing. */}
        <Card padding={[1, 1]} gap={0} tone={edge()} onPress={steps.toggle}>
          {line()}
          <Show when={say()}>
            <Divider />
          </Show>
          {bars}
        </Card>
      </Column>
    </Show>
  )

  const closed = () => (
    <EmptyState
      testTag="tab-closed"
      icon="x"
      title={closedTitle()}
      actions={
        <>
          <Show when={!isBlank(tab.url())}>
            <Button
              testTag="open-again"
              kind="primary"
              enabled={online() && !starting()}
              onPress={() => void openAt(tab.url(), wasIncognito, tab)}
            >
              Open it again
            </Button>
          </Show>
          <Button testTag="back-to-tabs" onPress={() => select(null)}>
            Back to tabs
          </Button>
        </>
      }
    />
  )

  if (!own) {
    return (
      <Page
        testTag="tab"
        title={title()}
        subtitle={hostOf(tab.url()) || null}
        subtitleMono
        actions={
          <IconButton
            testTag="tab-menu"
            ref={(node) => {
              menuButton = node
            }}
            visible={!tab.closed()}
            icon="ellipsis-vertical"
            label="Page menu"
            enabled={online()}
            onPress={() => void menu()}
          />
        }
        top={
          <Column testTag="tab-top">
            <Column testTag="bars-top">{wide() ? bars : null}</Column>
            {loading}
          </Column>
        }
        bottom={
          <Column testTag="tab-foot">
            {line()}
            {wide() ? null : bars}
          </Column>
        }
      >
        <Show when={!tab.closed()} fallback={closed()}>
          {view()}
        </Show>
      </Page>
    )
  }

  return (
    <Column testTag="tab" weight={1}>
      <Show when={!tab.closed()} fallback={<Middle>{closed()}</Middle>}>
        <Show when={kind === 'desk'}>
          {bars}
          <Divider />
        </Show>
        <Box weight={1} contentAlign="topCenter">
          <Box width={-1} height={-1} contentAlign="bottomCenter">
            {view()}
            {lastPicture()}
            <Show when={over}>
              <Dock />
            </Show>
          </Box>
          {loading}
        </Box>
        <Show when={!over}>
          <Show when={say()}>
            <Divider />
          </Show>
          {line()}
          <Show when={kind === 'dock'}>
            <Divider />
            {bars}
          </Show>
        </Show>
      </Show>
    </Column>
  )
}

/** Runs a menu choice; a failure is a toast in words. */
async function run(tab: OpenTab, action: (() => unknown) | undefined): Promise<void> {
  // The tab may have stopped while the menu was open: nothing goes to a dead session.
  if (!action || tab.closed()) return
  try {
    await action()
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
  }
}
