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
  IiiError,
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
import { hostOf, isBlank, isSecure, isWebUrl, NOT_WEB, tabTitle } from '../address'
import {
  browser,
  computerWire,
  EVENT,
  forSession,
  type HandoffRequested,
  type HandoffResolved,
  listen,
  PICK_TIMEOUT_MS,
  type Picked,
  type PickedEvent,
  pickedOf,
  type StepEvent,
  stepOf,
  WIRE,
} from '../api'
import { ask, asking, askWords } from '../chat'
import { readable, stamp } from '../format'
import { codeOf, copyOf, type Held, heldOf, linkOf, markOf, toChange } from '../part'
import { dismissFault, faultOf, filmOf, record, recordings, stopRecording } from '../recordings'
import {
  answerHandoff,
  askedOf,
  closeTab,
  currentStep,
  desk,
  framed,
  goTo,
  handoffOf,
  handoffOver,
  heardHandoff,
  heardSteps,
  history,
  hold,
  navigate,
  type OpenTab,
  openAt,
  openTab,
  pickAt,
  readSteps,
  refresh,
  select,
  sessionOf,
  since,
  starting,
  stay,
} from '../state'
import { Bars } from './bars'
import { Line, nameOf, type Say, useSteps } from './dock'
import { HeldCard } from './held'
import { type Acts, MoreSheet } from './more'
import { Recorder } from './recorder'
import { Middle, Picture } from './tabs'
import { WrongSheet } from './wrong'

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
/** That of what says on a computer that a page is recorded. */
const PILL = 340
/** How wide a page is here, for the Dock alone, which is there before a tab's first picture: the last one that said. */
const [across, setAcross] = createSignal(0)
/** From this width on a page sees a computer at its own size; a narrower one shows it smaller. */
const COMPUTER_ROOM = 900

/** For the agent that is asked for it. */
const INSTALL =
  "Install ffmpeg on the machine where the engine's browser worker runs, on its PATH. The worker needs it to record a page, and finds it without a restart. Tell me when it is there."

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
  const kind = !own ? 'classic' : desk() ? 'desk' : 'dock'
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
        if (p.session_id === tab.id) handoffOver(tab, p.handoff_id)
      }),
      listen<StepEvent>(EVENT.step, source, (p) => {
        const step = p.session_id === tab.id && stepOf(p.step)
        if (step) heardSteps(tab, [step])
      }),
      listen<PickedEvent>(EVENT.picked, source, (p) => {
        const part = p.session_id === tab.id && pickedOf(p.element)
        if (part) tab.picked?.(part)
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
  const zoomed = async (action: 'read' | 'in' | 'out' | 'reset') => {
    const isNew = tab.zooms()
    const level = await browser.zoom(tab.id, action)
    if (isNew()) tab.setZoom(level)
  }
  onMount(() => {
    if (!tab.waking()) zoomed('read').catch(() => {})
  })

  const handoff = createMemo(() => askedOf(tab))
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
    const fault = faultOf(tab.id)
    if (fault) {
      return fault.of === 'ffmpeg'
        ? {
            tag: 'record-error',
            icon: 'film',
            tone: 'warning',
            title: 'Recording needs ffmpeg',
            sub: "It isn't on the engine's machine",
            button: {
              tag: 'record-ask',
              text: askWords(tab.id, 'install it'),
              loading: asking(),
              press: () =>
                void run(tab, async () => {
                  // Something else may be wrong by the time the Chat is there.
                  if ((await ask(tab.id, INSTALL)) && faultOf(tab.id)?.of === 'ffmpeg') dismissFault(tab.id)
                }),
            },
            wide: true,
            dismiss: () => dismissFault(tab.id),
          }
        : {
            tag: 'record-error',
            icon: 'film',
            tone: 'danger',
            title: {
              start: "The recording didn't begin",
              unsure: 'The recording may not have begun',
              stop: "The recording wasn't saved",
            }[fault.of],
            sub: fault.detail,
            button: { tag: 'record-again', text: 'Record again', press: () => void record(tab) },
            wide: true,
            dismiss: () => dismissFault(tab.id),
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
        button: { tag: 'give-back', text: 'Give it back', loading: tab.taking(), press: () => void hold(tab, false) },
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
        : { tag: 'take-over', text: 'Take over', loading: tab.taking(), press: () => void hold(tab, true) },
    }
  })
  const steps = useSteps(say, tab)

  // ── A part of the page that the person holds ──────────────────────────────

  const [held, setHeld] = createSignal<Held | null>(null)
  const [mark, setMark] = createSignal<ReturnType<typeof markOf>>(null)
  let holds = 0
  let frame = { width: 0, height: 0 }
  const letGo = () => {
    holds++
    setHeld(null)
    setMark(null)
  }
  // What is told of a part after the person went to another tab is nobody's there.
  onCleanup(() => {
    holds++
  })
  // The mark doesn't follow a page that moves, and a part goes with its page.
  createEffect(on([tab.url, tab.arrivals, tab.closed], letGo, { defer: true }))
  createEffect(
    on(
      () => tab.steps()[0],
      () => setMark(null),
      { defer: true },
    ),
  )

  // ── Being recorded ────────────────────────────────────────────────────────

  const filming = () => filmOf(tab.id)
  /** The bar gives its place to the line that says so, until that is pressed. */
  const [barToo, setBarToo] = createSignal(false)
  createEffect(
    on(
      () => filming() === undefined,
      () => setBarToo(false),
      { defer: true },
    ),
  )
  const barAway = () => kind === 'dock' && filming() !== undefined && !barToo() && !tab.editing() && !tab.find()
  const stop = () => {
    const rec = filming()?.rec
    if (rec) void stopRecording(rec)
  }
  const recorder = (press?: () => void) => (
    <Show when={filming()}>
      {(film: () => NonNullable<ReturnType<typeof filming>>) => (
        <Recorder film={film()} onStop={stop} onPress={press} />
      )}
    </Show>
  )
  const toBar = () => {
    if (reading()) setReading(false)
    else setBarToo((shown) => !shown)
  }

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
      if (now) {
        steps.close()
        letGo()
      }
    }),
  )
  // A request or a fault stays in view.
  const stays = () => {
    const s = say()
    return !asked() && s !== null && (s.asks || ['load-error', 'view-error', 'record-error', 'offline'].includes(s.tag))
  }
  const small = () =>
    reading() && !stays() && !held() && !tab.editing() && !tab.find() && (filming() === undefined || asked())
  const drag = (way: string) => {
    setMark(null)
    const up = way === 'up' || asked()
    setReading(up)
    if (up) steps.close()
  }

  /**
   * What is at a point of the page, or null: nothing that the worker can tell,
   * or not in time. What it tells names neither the point nor who asked. So one
   * is asked at a time: a later press waits for the former's end, also when
   * nobody waits for that one any more.
   */
  const partAt = (x: number, y: number, wanted: () => boolean) =>
    new Promise<Held | null>((resolve) => {
      let waits = true
      const over = (part: Picked | null) => {
        waits = false
        clearTimeout(timer)
        resolve(part && heldOf(part, x, y))
      }
      const timer = setTimeout(() => over(null), PICK_TIMEOUT_MS)
      tab.picking = tab.picking.then(() => (waits && wanted() ? pickAt(tab, x, y).then(over) : over(null)))
    })

  const zoom = async (action: 'in' | 'out' | 'reset') => {
    await zoomed(action)
    setMark(null)
  }

  const screenshot = async () => {
    const isHere = stay()
    const shot = await browser.screenshot(tab.id)
    if (!isHere()) {
      iii.ui.toast('You left the page before its picture was there')
      return
    }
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
      title: 'Picture',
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
      title: `Forget ${host}?`,
      message: 'Its cookies, its cache and its storage go, and so does your sign-in there.',
      confirm: 'Forget',
      destructive: true,
    })
    if (!ok) return
    // The worker takes the site that is there by now, which nobody asked about.
    if ((hostOf(tab.url()) || 'this site') !== host) {
      iii.ui.toast('The page changed meanwhile')
      return
    }
    const cleared = await browser.clearData(tab.id)
    iii.ui.toast(cleared.length ? `Forgot its ${cleared.join(', ')}` : 'Nothing to forget for this site')
    await history(tab, 'reload')
  }

  const devtools = (page: 'console' | 'network') => goTo(page, { session: tab.id })

  const visits = async () => {
    const picked = await goTo<{ url: string }>('history', { session: tab.id })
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

  const filmed = createMemo(() => recordings()?.filter((r) => r.tab === tab.id).length ?? 0)

  const [more, setMore] = createSignal(false)
  const [wrong, setWrong] = createSignal(false)
  // They go with the tab: one that comes back finds them put away.
  createEffect(() => {
    if (!tab.closed()) return
    setMore(false)
    setWrong(false)
  })
  const acts: Acts = {
    forward: () => history(tab, 'forward'),
    reload: () => history(tab, 'reload'),
    find: () => tab.setFind(tab.find() ?? { query: '', count: 0, index: 0 }),
    picture: screenshot,
    record: () => (filming() ? stop() : record(tab)),
    recordings: () => goTo('recordings', { session: tab.id }),
    wrong: () => setWrong(true),
    visits,
    zoom,
    phone: (on) => {
      letGo()
      tab.setPhone(on)
    },
    type: () => tab.setKeyboard(true),
    copy: copyUrl,
    share: () => iii.share({ text: tab.url(), title: title() }),
    outside: openOutside,
    forget: clearSiteData,
    close: () => closeTab(tab.id),
  }

  // On what is touched the three dots open a sheet; a computer has a menu at the pointer for them.
  const menu = async () => {
    if (kind === 'dock') {
      setMore(true)
      return
    }
    const wrongs = sessionOf(tab.id)?.wrong
    const made = filming()?.rec
    const items: [MenuAction, () => unknown][] = [
      [{ label: 'Find in page', icon: 'search' }, acts.find],
      [{ label: 'Zoom in', icon: 'zoom-in' }, () => zoom('in')],
      [{ label: 'Zoom out', icon: 'zoom-out' }, () => zoom('out')],
      [{ label: 'Actual size', hint: `${tab.zoom()}%` }, () => zoom('reset')],
      [{ label: 'Picture', icon: 'camera' }, screenshot],
      // What it says is what it does, though somebody records the page, or records it anew, while the menu is there.
      // Neither is there while a recording is about to begin or to end: an item of a menu can't be disabled.
      ...((filming()?.busy
        ? []
        : [
            made
              ? [{ label: 'Stop recording', icon: 'circle-stop' }, () => stopRecording(made)]
              : [{ label: 'Record', icon: 'film' }, () => record(tab)],
          ]) as [MenuAction, () => unknown][]),
      ...(filmed()
        ? ([[{ label: 'Recordings', icon: 'file-video', hint: String(filmed()) }, acts.recordings]] as [
            MenuAction,
            () => unknown,
          ][])
        : []),
      ...(readOnly()
        ? []
        : ([
            [
              { label: tab.phone() ? 'Show the site as a computer' : 'Show the site as a phone', icon: 'monitor' },
              () => acts.phone(!tab.phone()),
            ],
          ] as [MenuAction, () => unknown][])),
      [{ label: 'What went wrong', icon: 'circle-alert', hint: wrongs ? String(wrongs) : undefined }, acts.wrong],
      [{ label: 'Console', icon: 'terminal' }, () => devtools('console')],
      [{ label: 'Network', icon: 'network' }, () => devtools('network')],
      [{ label: 'Where this tab was', icon: 'history' }, visits],
      [{ label: 'Copy the address', icon: 'copy' }, copyUrl],
      [{ label: 'Share the address', icon: 'share-2' }, acts.share],
      [{ label: 'Open in browser', icon: 'external-link' }, openOutside],
      [{ label: 'Forget this site…', icon: 'trash', destructive: true }, clearSiteData],
      [{ label: 'Close tab', icon: 'x' }, acts.close],
    ]
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      title: title(),
      subtitle: hostOf(tab.url()) || undefined,
      actions: items.map(([action]) => action),
    })
    await run(tab, items[choice]?.[1])
  }

  const copyText = async (text: string, said: string) => {
    await iii.clipboard.writeText(text)
    iii.ui.toast(said)
  }

  /** All of it or none of it: the worker tells a long part's beginning, and the page has the rest. */
  const copyPart = async (h: Held, what: 'text' | 'code') => {
    const ours = what === 'code' ? codeOf(h) : h.text
    // The page tells its words as it shows them, line by line.
    const asked = what === 'code' && ours ? '' : await browser.textOf(tab.id, copyOf(h, what)).catch(() => '')
    const all = asked || ours
    if (all) await copyText(all, what === 'code' ? 'Its HTML is copied' : 'Copied')
    else iii.ui.toast("It couldn't be copied whole", 'error')
  }

  const openLink = async (h: Held) => {
    const url = await browser.textOf(tab.id, linkOf(h))
    if (!url) iii.ui.toast('There is no link there')
    else if (!isWebUrl(url)) iii.ui.toast(NOT_WEB, 'error')
    else await openAt(url, sessionOf(tab.id)?.incognito === true, tab)
  }

  const change = async (h: Held, wish: string) => {
    // Another part may be held by the time the Chat is there.
    if ((await ask(tab.id, toChange(tab.url(), tab.id, h, wish))) && held() === h) letGo()
  }

  /** What a press at a point of the page does there, as with a mouse. */
  const pointActs = (x: number, y: number): [MenuAction, () => unknown][] => [
    [{ label: 'Right-click here', icon: 'mouse-pointer-click' }, () => browser.click(tab.id, x, y, 'right')],
    [
      { label: 'Type here', icon: 'type' },
      async () => {
        await browser.click(tab.id, x, y, 'left')
        tab.setKeyboard(true)
      },
    ],
  ]
  const addressAct: [MenuAction, () => unknown] = [{ label: 'Copy the address', icon: 'copy' }, copyUrl]
  /** A menu for what is held, or for the page as it is now: what is chosen in it is not for the page after it. */
  const choose = async (items: [MenuAction, () => unknown][], h?: Held) => {
    const hold = holds
    const choice = await iii.ui.actionMenu(null, {
      ...(h ? { title: h.name, subtitle: h.selector } : {}),
      actions: items.map(([action]) => action),
    })
    if (items[choice] && hold !== holds) iii.ui.toast('The page changed meanwhile')
    else await run(tab, items[choice]?.[1])
  }

  // A long press on the page, at (x, y) in page coordinates.
  const pageMenu = async (x: unknown, y: unknown) => {
    // Clicks need a point on the page; without one, only the address is offered.
    const isPoint = typeof x === 'number' && Number.isFinite(x) && typeof y === 'number' && Number.isFinite(y)
    if (readOnly() || !isPoint) {
      await choose([addressAct])
      return
    }
    const px = x as number
    const py = y as number
    const hold = ++holds
    const isHere = stay()
    const h = await partAt(px, py, () => hold === holds)
    if (hold !== holds || tab.closed() || !isHere()) return
    if (!h) {
      await choose([...pointActs(px, py), addressAct])
      return
    }
    setMark(markOf(h, frame.width, frame.height))
    if (over) {
      steps.close()
      setHeld(h)
      return
    }
    await choose(
      [
        [{ label: 'Copy', icon: 'copy' }, () => copyPart(h, 'text')],
        [{ label: 'Open in a new tab', icon: 'square-plus' }, () => openLink(h)],
        [{ label: 'Copy its code', icon: 'code' }, () => copyPart(h, 'code')],
        [{ label: askWords(tab.id, 'change it'), icon: 'message-circle' }, () => change(h, '')],
        ...pointActs(px, py),
        addressAct,
      ],
      h,
    )
    if (hold === holds) setMark(null)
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
      away={(!over && !desk() && !wide() && tab.keyboard()) || barAway()}
      onRecord={kind === 'desk' ? () => void run(tab, acts.record) : undefined}
      recording={filming() !== undefined}
      recordBusy={filming()?.busy !== undefined}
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
  const holding = () => (
    <Show when={held()} keyed>
      {(h: Held) => (
        <>
          <HeldCard
            tab={tab}
            held={h}
            onCopy={() => void run(tab, () => copyPart(h, 'text'))}
            onNewTab={() => void run(tab, () => openLink(h))}
            onHtml={() => void run(tab, () => copyPart(h, 'code'))}
            onMore={() => void choose([...pointActs(h.x, h.y), addressAct])}
            onAsk={(wish) => void run(tab, () => change(h, wish))}
            onClose={letGo}
          />
          <Divider />
        </>
      )}
    </Show>
  )
  // Each is there from the first time it is opened, to go as it came.
  const wasMore = createMemo<boolean>((was) => was || more(), false)
  const wasWrong = createMemo<boolean>((was) => was || wrong(), false)
  const sheets = (
    <>
      <Show when={wasMore()}>
        <MoreSheet
          tab={tab}
          title={title()}
          recording={filming() !== undefined}
          recordings={filmed()}
          recordBusy={filming()?.busy !== undefined}
          open={more()}
          acts={acts}
          run={(act) => void run(tab, act)}
          onClose={() => setMore(false)}
        />
      </Show>
      <Show when={wasWrong()}>
        <WrongSheet
          tab={tab}
          open={wrong()}
          onClose={() => setWrong(false)}
          onAll={(page) => {
            setWrong(false)
            void run(tab, () => devtools(page))
          }}
        />
      </Show>
    </>
  )
  const loading = <Progress testTag="loading" visible={tab.loading() && !tab.closed()} tone="accent" />

  // A page that sees a computer is as wide as one, also where the screen isn't: it is shown smaller, and can be
  // enlarged. How tall it is then goes by the place it has, which is asked for first. As a phone's it is as large as
  // its place, so what it said then holds. A picture still on its way from when it was a computer's is too wide to count.
  // Today's iii apps tell `width` only to a script that declares catalogue 5, and this one declares 1: a window that
  // changes within its class isn't measured again.
  const place = () => `${iii.env.windowClass} ${iii.env.width} ${props.tabsHidden()}`
  const shrunk = createMemo(() => {
    const at = tab.room()
    return !tab.phone() && at?.place === place() && at.width < COMPUTER_ROOM ? at.height / at.width : null
  })
  const wire = createMemo(() => {
    const tall = shrunk()
    return tall === null ? WIRE : computerWire(tall)
  })

  const view = () => (
    <RemoteScreen
      testTag="screen"
      weight={own ? undefined : 1}
      width={own ? -1 : undefined}
      height={own ? -1 : undefined}
      session={tab.id}
      wire={wire()}
      mobile={tab.phone()}
      mode={readOnly() ? 'view' : 'interact'}
      enabled={live()}
      keyboard={tab.keyboard()}
      placeholder={tab.waking() ? 'Waking the tab…' : 'Loading…'}
      onReady={() => {
        tab.setWaking(false)
        setViewError(null)
      }}
      onFrame={(width: number, height: number, modeChanged?: unknown) => {
        // A page that is only looked at keeps a width of its own, as a computer's does.
        if (!readOnly() && shrunk() === null) {
          tab.setRoom({ width, height, place: place() })
          setAcross(width)
        }
        if (width !== frame.width || height !== frame.height) setMark(null)
        frame = { width, height }
        framed(tab, width, modeChanged)
      }}
      onError={(message: string) => setViewError(message || 'The page stopped streaming.')}
      onKeyboard={(open: boolean) => tab.setKeyboard(open === true)}
      onLongPress={(x: number, y: number) => void pageMenu(x, y)}
      {...(since(6) ? { zoom: shrunk() !== null } : {})}
      {...(since(9) ? { mark: mark() } : {})}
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
  /** The line is there: a part that is held takes its place, and so does a recording as the person reads on. */
  const lined = () => say() !== null && (stays() || (!held() && !(filming() && reading())))
  const Dock = () => (
    <Show
      when={!small()}
      fallback={
        <Column padding={[0, 0, 6, 0]}>
          <Button
            testTag="dock-small"
            small
            icon={filming() ? 'film' : isSecure(tab.url()) ? 'lock' : 'globe'}
            onPress={() => setReading(false)}
          >
            {filming() ? 'Recording' : hostOf(tab.url()) || 'New tab'}
          </Button>
        </Column>
      }
    >
      <Column testTag="dock" width={wide() && across() > DOCK ? DOCK : -1} padding={[0, 8, 8, 8]}>
        {/* Pressed between its buttons it does what its line does: the page under it hears nothing. */}
        <Card padding={[1, 1]} gap={0} tone={edge()} onPress={() => (filming() && !lined() ? toBar() : steps.toggle())}>
          {holding()}
          <Show when={lined()}>
            {line()}
            <Divider />
          </Show>
          {recorder(toBar)}
          <Show when={filming() && !barAway()}>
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
            {recorder()}
            {wide() ? null : bars}
          </Column>
        }
      >
        <Show when={!tab.closed()} fallback={closed()}>
          {view()}
        </Show>
        {sheets}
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
            <Show when={kind === 'desk' && filming()}>
              <Column testTag="recorder-pill" width={PILL} padding={[0, 0, 12, 0]}>
                <Card padding={[1, 1]} gap={0}>
                  {recorder()}
                </Card>
              </Column>
            </Show>
          </Box>
          {loading}
        </Box>
        {sheets}
        <Show when={!over}>
          <Show when={say()}>
            <Divider />
          </Show>
          {line()}
          <Show when={kind === 'dock'}>
            <Divider />
            {recorder(toBar)}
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
    // The person thought better of it, where the iii app asked them: nothing happened.
    if (!(err instanceof IiiError && err.code === 'cancelled')) iii.ui.toast(readable(err), 'error')
  }
}
