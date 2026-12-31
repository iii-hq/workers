import {
  Button,
  type ComposerControlProps,
  ConfirmDialog,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
  IconButton,
  uiClasses,
  WorkerConfigurationDialog,
  type WorkerConfigurationPanelProps,
} from '@iii-dev/console-ui'
import { ArrowLeft, ChevronDown, CircleOff, Info, MousePointerClick, SearchCode, Wrench } from '@iii-workers/icons'
import {
  type ComponentType,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { AddJudgePanel, type AddState } from './add'
import {
  ADD_GIVE_UP_MS,
  addWorker,
  answerThroughCodex,
  codexConnected,
  type Engine,
  type JudgeProvider,
  type JudgeSettings,
  listJudges,
  message,
  readJudgeSettings,
  removeWorker,
  setDefaultJudge,
} from './engine'
import {
  anyJudgeAnswers,
  type ConfigureTarget,
  JUDGE_OFF,
  JudgeMark,
  JudgesPanel,
  judgeName,
  providerTarget,
  type RemoveTarget,
  WarningDot,
} from './judges'

/**
 * Session metadata key the harness reads at the start of every turn and
 * stamps on the turn's context (`iii.judge.provider` baggage), so every judge
 * call that turn causes routes to it. Absent = the judge settings' default.
 */
export const SESSION_PROVIDER_KEY = 'judge_provider'
/** The shared picker-page motion; its CSS ships with every console. */
const PICKER_PAGE = uiClasses.motionPickerPage ?? 'iii-ui-motion-picker-page'
/** How long a page that is leaving stays rendered: the slide out. */
const PAGE_TRANSITION_MS = 250
/** A burst of engine changes (a worker registering its functions) reads once. */
const LIVE_DEBOUNCE_MS = 300

/** The hub's configuration entry under its default name. */
const HUB_CONFIGURATION = 'judge'
/** Every provider's configuration entry under its default name starts with this. */
const PROVIDER_CONFIGURATION_PREFIX = 'judge-'

/**
 * The `configuration::on-updated` filters for the entries this picker reads:
 * `ids` (the hub's, and each listed judge's under whatever name it uses) and
 * every `judge-*` entry, so a judge not listed yet is news too.
 */
function configurationFilters(ids: readonly string[]): Record<string, unknown> {
  return {
    $or: [{ 'input.id': { $in: [...ids] } }, { 'input.id': { $prefix: PROVIDER_CONFIGURATION_PREFIX } }],
  }
}

function dispose(off: (() => void) | null) {
  try {
    off?.()
  } catch {
    // already gone
  }
}

/** Unique per mounted picker: two pickers never share a handler. */
let liveSeq = 0
/** Whether the default had nothing wrong when it was last read: each chat's picker reads it anew. */
let defaultWasFine = true

/** For tests: nothing read yet. */
export function forgetDefault() {
  defaultWasFine = true
}

type Page = 'judges' | 'add' | 'configure'

/** What the judge is and where a session's choice takes effect. */
function JudgeHelp() {
  return (
    <span className="judge-ui-session-help">
      <strong className="judge-ui-session-help-title">Decision model</strong>
      <span className="judge-ui-session-help-lead">
        A small, fast model that answers the agent’s typed questions (yes or no, pick one, a score) instead of the chat
        model. In this chat it:
      </span>
      <ul className="judge-ui-session-help-list">
        <li className="judge-ui-session-help-item">
          <SearchCode size={16} aria-hidden />
          <span className="judge-ui-session-help-item-copy">
            <span className="judge-ui-session-help-item-title">Function search</span>
            <span className="judge-ui-session-help-item-description">Picks the right function for a call</span>
          </span>
        </li>
        <li className="judge-ui-session-help-item">
          <Wrench size={16} aria-hidden />
          <span className="judge-ui-session-help-item-copy">
            <span className="judge-ui-session-help-item-title">Argument repair</span>
            <span className="judge-ui-session-help-item-description">Fixes a broken function call before it fails</span>
          </span>
        </li>
        <li className="judge-ui-session-help-item">
          <MousePointerClick size={16} aria-hidden />
          <span className="judge-ui-session-help-item-copy">
            <span className="judge-ui-session-help-item-title">Browser actions</span>
            <span className="judge-ui-session-help-item-description">Chooses what to click on a page</span>
          </span>
        </li>
      </ul>
      <span className="judge-ui-session-help-foot">
        A change applies from the next turn. Off, the agent decides on its own.
      </span>
    </span>
  )
}

/**
 * Bind the composer control to the console's engine client once.
 * `configurationPanel` is the Console's inline settings editor
 * (`host.components.WorkerConfigurationPanel`); without it, Configure opens
 * the worker in Settings.
 */
export function createJudgeSessionControl(
  iii: Engine,
  configurationPanel?: ComponentType<WorkerConfigurationPanelProps>,
) {
  return function JudgeSessionControl(props: ComposerControlProps) {
    return <JudgeSessionPicker {...props} iii={iii} configurationPanel={configurationPanel} />
  }
}

function SubpageHeader({
  title,
  description,
  onBack,
  backRef,
  backLabel = 'Back to decision models',
}: {
  title: string
  description: string
  onBack(): void
  backRef: RefObject<HTMLButtonElement | null>
  /** Where Back goes, said: the list, or the add page that opened these settings. */
  backLabel?: string
}) {
  return (
    <div className="judge-ui-session-subheader">
      <IconButton ref={backRef} label={backLabel} tooltip={false} variant="ghost" onClick={onBack}>
        <ArrowLeft size={16} aria-hidden />
      </IconButton>
      <div className="judge-ui-session-subheader-copy">
        <h2 className="judge-ui-session-subtitle">{title}</h2>
        <p className="judge-ui-session-subdescription">{description}</p>
      </div>
    </div>
  )
}

function PickerPage({ page, active, children }: { page: Page; active: boolean; children: ReactNode }) {
  return (
    <div
      className={`judge-ui-session-page ${PICKER_PAGE}`}
      data-page={page}
      data-active={active}
      aria-hidden={!active}
      inert={!active}
    >
      {children}
    </div>
  )
}

/**
 * The judge provider for THIS session, beside the model picker and built
 * like it: a filter, a rail of judges with the add button, the choices
 * grouped with a Configure each, and pages that slide in for adding a judge
 * from the registry and for a judge's settings, edited right here. Like the
 * model, a choice applies from the session's next turn and never touches
 * other sessions or the judge's default.
 */
export function JudgeSessionPicker({
  iii,
  metadata,
  setMetadata,
  reportAtDefault,
  configurationPanel: ConfigurationPanel,
}: ComposerControlProps & { iii: Engine; configurationPanel?: ComponentType<WorkerConfigurationPanelProps> }) {
  const raw = metadata[SESSION_PROVIDER_KEY]
  const stored = typeof raw === 'string' && raw ? raw : undefined
  const [open, setOpen] = useState(false)
  const [page, setPage] = useState<Page>('judges')
  // The settings page keeps its content while it slides out.
  const [configuring, setConfiguring] = useState<ConfigureTarget | null>(null)
  const [shownConfiguring, setShownConfiguring] = useState<ConfigureTarget | null>(null)
  const [addShown, setAddShown] = useState(false)
  // The settings page has edits not saved; leaving asks first.
  const [dirty, setDirty] = useState(false)
  const [leaving, setLeaving] = useState<{ run(): void } | null>(null)
  // Consoles without the inline editor open the worker in Settings.
  const [settingsDialog, setSettingsDialog] = useState<string | null>(null)
  // The judge whose removal is being confirmed; the menu closes for it.
  const [removing, setRemoving] = useState<RemoveTarget | null>(null)
  // null = not listed yet; both load on mount, for the menu button's warning.
  const [providers, setProviders] = useState<JudgeProvider[] | null>(null)
  const [listError, setListError] = useState<string | null>(null)
  const [settings, setSettings] = useState<JudgeSettings | null>(null)
  // Answered or failed: with no settings then, nobody knows the default.
  const [settingsRead, setSettingsRead] = useState(false)
  // Kept across pages and reopenings: a compose::add outlives the menu.
  const [adds, setAdds] = useState<ReadonlyMap<string, AddState>>(new Map())
  // Codex is signed in here: the OpenAI judge can answer with it, no key.
  const [codex, setCodex] = useState(false)
  // Judge workers asked to answer through Codex, until their setting is written.
  const viaCodex = useRef(new Set<string>())
  // Judges this picker already made the default, so it happens once each.
  const promoted = useRef(new Set<string>())
  const addBackRef = useRef<HTMLButtonElement>(null)
  const configureBackRef = useRef<HTMLButtonElement>(null)
  const pagesRef = useRef<HTMLDivElement>(null)
  // The control on the judges page that left it, to return to.
  const returnFocusRef = useRef<HTMLElement | null>(null)
  // The settings page opened from the add page (a row's Configure or Add
  // key): Back returns there, to that button.
  const [configureFrom, setConfigureFrom] = useState<'judges' | 'add'>('judges')
  const addReturnFocusRef = useRef<{ element: HTMLElement; row: string | undefined } | null>(null)
  // Judges already added when the add page opened: one added since is what
  // focus lands on back on the list.
  const addedBefore = useRef<ReadonlySet<string>>(new Set())

  // Also settles adds: one is done once its judge registers (read again on
  // the engine's own change events), stuck after ADD_GIVE_UP_MS.
  const refresh = useCallback(() => {
    // Without the settings the Default row has no name and no Configure.
    readJudgeSettings(iii)
      .then(setSettings)
      .catch(() => {})
      .finally(() => setSettingsRead(true))
    codexConnected(iii).then(setCodex)
    listJudges(iii)
      .then((list) => {
        setProviders(list)
        setListError(null)
        const registered = new Set(list.map((entry) => entry.provider))
        const now = Date.now()
        setAdds((current) => {
          const next = new Map(current)
          for (const [worker, add] of current) {
            if (add.kind === 'done') continue
            // A judge that registers is added, even after an add reported failure.
            if (registered.has(worker.slice('judge-'.length))) next.set(worker, { kind: 'done' })
            else if (add.kind === 'adding' && now - add.since > ADD_GIVE_UP_MS)
              next.set(worker, {
                kind: 'failed',
                error: 'Not registered after 10 minutes; check Settings → Workers.',
                at: now,
              })
          }
          return next
        })
      })
      .catch((error: unknown) => {
        setListError(message(error))
        setProviders((current) => current ?? [])
      })
  }, [iii])

  // Configuration entries this picker reads by id: the hub's and each listed
  // judge's, whatever their names. A stable key, so the observer below
  // changes only when the set does.
  const configurationKey = JSON.stringify(
    [
      ...new Set(
        [
          HUB_CONFIGURATION,
          settings?.configurationId,
          ...(providers ?? []).map((entry) => entry.configurationId),
        ].filter((id): id is string => typeof id === 'string'),
      ),
    ].sort(),
  )
  // One configuration handler per mounted picker; its observer follows
  // `configurationKey`.
  const [configurationHandler] = useState(() => `iii::judge-ui::session::configuration-${++liveSeq}`)
  const configurationObserver = useRef<(() => void) | null>(null)

  // The list follows the engine, never a timer, while the picker is on
  // screen: the menu button warns about a choice that would not be used. A
  // judge registering or going away (an add landing, late or not) is a call
  // of `engine::on-functions-changed`, a settings change one of
  // `configuration::on-updated` (observed below, for the entries this picker
  // reads), a key stored as a secret one of `secrets::on-changed`.
  useEffect(() => {
    refresh()
    const seq = ++liveSeq
    const functionsHandler = `iii::judge-ui::session::functions-${seq}`
    const secretsHandler = `iii::judge-ui::session::secrets-${seq}`
    let timer: ReturnType<typeof setTimeout> | null = null
    const schedule = () => {
      if (timer !== null) clearTimeout(timer)
      timer = setTimeout(() => {
        timer = null
        refresh()
      }, LIVE_DEBOUNCE_MS)
    }
    const offHandlers = [
      iii.on(functionsHandler, schedule),
      iii.on(configurationHandler, schedule),
      iii.on(secretsHandler, schedule),
    ]
    const offObservers = [
      { source: 'engine::on-functions-changed', handler: functionsHandler },
      { source: 'secrets::on-changed', handler: secretsHandler },
    ].flatMap(({ source, handler }) => {
      try {
        return [iii.observe(source, `${handler}::${iii.browserId}`)]
      } catch {
        // No engine to observe through: the menu reads on open.
        return []
      }
    })
    return () => {
      if (timer !== null) clearTimeout(timer)
      for (const off of [...offObservers, ...offHandlers]) dispose(off)
    }
  }, [iii, refresh, configurationHandler])

  // The `configuration::on-updated` observer selects the entries this picker
  // reads with an `input.id` filter. When the set changes (a judge listed
  // under another name, the hub's id read), the new observer is observed
  // before the old one is disposed.
  useEffect(() => {
    const previous = configurationObserver.current
    try {
      configurationObserver.current = iii.observe(
        { function_id: 'configuration::on-updated', filters: configurationFilters(JSON.parse(configurationKey)) },
        `${configurationHandler}::${iii.browserId}`,
      )
    } catch {
      // No engine to observe through: the menu reads on open.
      return
    }
    dispose(previous)
  }, [iii, configurationHandler, configurationKey])
  // Unmounting disposes the configuration observer.
  useEffect(
    () => () => {
      dispose(configurationObserver.current)
      configurationObserver.current = null
    },
    [],
  )

  // A judge asked to answer through Codex gets that one setting as soon as
  // its worker has registered its configuration entry.
  useEffect(() => {
    for (const worker of viaCodex.current) {
      const entry = providers?.find(
        (candidate) => candidate.worker === worker || `judge-${candidate.provider}` === worker,
      )
      if (!entry?.configurationId) continue
      viaCodex.current.delete(worker)
      answerThroughCodex(iii, entry.configurationId)
        .then(() => {
          setAdds((current) => new Map(current).set(worker, { kind: 'done' }))
          refresh()
        })
        .catch((error: unknown) =>
          setAdds((current) => new Map(current).set(worker, { kind: 'failed', error: message(error), at: Date.now() })),
        )
    }
  }, [iii, providers, refresh])

  // Adding a judge because none answers is asking for it to answer: once a
  // judge added from here can, and the default still cannot, it becomes the
  // default, so the chat follows it without a second trip to the settings.
  useEffect(() => {
    if (!providers || !settings) return
    const current = providers.find((entry) => entry.provider === settings.provider)
    if (current && !current.problem) return
    for (const [worker, add] of adds) {
      if (add.kind !== 'done' || promoted.current.has(worker)) continue
      const entry = providers.find((candidate) => `judge-${candidate.provider}` === worker)
      if (!entry || entry.problem) continue
      promoted.current.add(worker)
      setDefaultJudge(iii, settings, entry.provider)
        .then(refresh)
        .catch(() => promoted.current.delete(worker))
      break
    }
  }, [iii, providers, settings, adds, refresh])

  // A page that left keeps its content until it has slid out.
  useEffect(() => {
    if (configuring || !shownConfiguring) return
    const timer = setTimeout(() => setShownConfiguring(null), PAGE_TRANSITION_MS)
    return () => clearTimeout(timer)
  }, [configuring, shownConfiguring])
  // The add page also stays while the settings page it opened is in front,
  // so Back finds its rows (and their progress) as they were.
  const keepAdd = page === 'add' || (page === 'configure' && configureFrom === 'add')
  useEffect(() => {
    if (keepAdd || !addShown) return
    const timer = setTimeout(() => setAddShown(false), PAGE_TRANSITION_MS)
    return () => clearTimeout(timer)
  }, [keepAdd, addShown])

  // Focus follows the page: a subpage starts on its back button, and coming
  // back returns to the control that left. A judge added on the add page is
  // what the list returns to: the new row, not the button that went to add
  // it (which the empty state's add button no longer is, once one answers).
  // Focus never falls to the page behind the menu.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `adds` is read when the page changes, not followed
  useEffect(() => {
    if (!open) return
    if (page === 'judges') {
      const origin = returnFocusRef.current
      returnFocusRef.current = null
      const list = pagesRef.current?.querySelector<HTMLElement>('[data-page="judges"]')
      const added = [...adds].find(([worker, add]) => add.kind === 'done' && !addedBefore.current.has(worker))?.[0]
      addedBefore.current = new Set()
      const target =
        (added
          ? list?.querySelector<HTMLElement>(`[data-judge-option="${CSS.escape(added.slice('judge-'.length))}"]`)
          : null) ??
        (origin?.isConnected ? origin : null) ??
        list?.querySelector<HTMLElement>('[data-judge-add]') ??
        list?.querySelector<HTMLElement>('[data-judge-option]')
      target?.focus()
      return
    }
    if (page === 'add' && addReturnFocusRef.current) {
      const { element, row } = addReturnFocusRef.current
      addReturnFocusRef.current = null
      // The row's button, or the row when its button has changed since.
      const target = element.isConnected
        ? element
        : row
          ? pagesRef.current?.querySelector<HTMLElement>(`[data-page="add"] [data-judge-row="${CSS.escape(row)}"]`)
          : null
      if (target) {
        target.focus()
        return
      }
    }
    const back = (page === 'add' ? addBackRef : configureBackRef).current
    back?.focus()
    const frame = requestAnimationFrame(() => back?.focus())
    return () => cancelAnimationFrame(frame)
  }, [open, page])

  /** Run `action`, after the operator agrees to drop unsaved settings. */
  const guard = (action: () => void) => {
    if (page === 'configure' && dirty) setLeaving({ run: action })
    else action()
  }
  const remember = () => {
    returnFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
  }
  const leaveSubpage = () => {
    setLeaving(null)
    setDirty(false)
    setConfiguring(null)
    setPage('judges')
  }
  /** One page back: the settings page to the page that opened it, the add page to the list. */
  const back = () => {
    if (page === 'configure' && configureFrom === 'add') {
      guard(() => {
        setLeaving(null)
        setDirty(false)
        setConfiguring(null)
        setPage('add')
      })
      return
    }
    guard(leaveSubpage)
  }

  const onOpenChange = (next: boolean) => {
    if (next) {
      setOpen(true)
      setListError(null)
      refresh()
      return
    }
    guard(() => {
      leaveSubpage()
      returnFocusRef.current = null
      addReturnFocusRef.current = null
      setOpen(false)
    })
  }

  const configure = (target: ConfigureTarget) => {
    if (!ConfigurationPanel) {
      setOpen(false)
      setSettingsDialog(target.configurationId)
      return
    }
    if (page === 'judges') remember()
    if (page === 'add') {
      const element = document.activeElement instanceof HTMLElement ? document.activeElement : null
      addReturnFocusRef.current = element
        ? { element, row: element.closest<HTMLElement>('[data-judge-row]')?.dataset.judgeRow }
        : null
    }
    setConfigureFrom(page === 'add' ? 'add' : 'judges')
    setLeaving(null)
    setDirty(false)
    setConfiguring(target)
    setShownConfiguring(target)
    setPage('configure')
  }
  const openAdd = () => {
    remember()
    addedBefore.current = new Set([...adds].flatMap(([worker, add]) => (add.kind === 'done' ? [worker] : [])))
    setAddShown(true)
    setPage('add')
  }

  /** The switch: off, or back to Default. The menu stays open. */
  const toggle = (on: boolean) => {
    setMetadata({ [SESSION_PROVIDER_KEY]: on ? undefined : JUDGE_OFF })
  }

  const choose = (value: string | undefined) => {
    setMetadata({ [SESSION_PROVIDER_KEY]: value })
    setOpen(false)
    // A local provider loads its model on first use: start that now, not on
    // the session's next turn, whose short judge calls would time out on it.
    if (value && value !== JUDGE_OFF) {
      iii.call('judge::models::list', { provider: value, timeout_ms: 1_000 }, { timeoutMs: 10_000 }).catch(() => {})
    }
  }

  const askRemove = (target: RemoveTarget) => {
    returnFocusRef.current = null
    setOpen(false)
    setRemoving(target)
  }

  /**
   * Take the judge's worker out of the project. It stops and leaves the
   * compose file, so it drops off this list and the Add a judge page offers
   * it again. A chat that chose it goes back to the default.
   */
  const removeJudge = async (target: RemoveTarget) => {
    await removeWorker(iii, target.worker)
    if (stored === target.provider) setMetadata({ [SESSION_PROVIDER_KEY]: undefined })
    setAdds((current) => {
      if (!current.has(target.worker)) return current
      const next = new Map(current)
      next.delete(target.worker)
      return next
    })
    setProviders((current) => current?.filter((entry) => entry.provider !== target.provider) ?? current)
    refresh()
  }

  const addJudge = (worker: string) => {
    setAdds((current) => new Map(current).set(worker, { kind: 'adding', since: Date.now() }))
    // Only an add still in progress fails: a registered judge stays added.
    addWorker(
      iii,
      worker,
      (error) =>
        setAdds((current) =>
          current.get(worker)?.kind === 'adding'
            ? new Map(current).set(worker, { kind: 'failed', error, at: Date.now() })
            : current,
        ),
      // What the add waits on (the Compose daemon registering), while it does.
      (note) =>
        setAdds((current) => {
          const entry = current.get(worker)
          if (entry?.kind !== 'adding') return current
          return new Map(current).set(worker, { ...entry, note: note ?? undefined })
        }),
    )
  }

  /** Answer with the Codex sign-in: the setting alone when the judge runs, the add first when it does not. */
  const answerWithCodex = (worker: string) => {
    viaCodex.current.add(worker)
    const running = providers?.some((entry) => `judge-${entry.provider}` === worker)
    if (running) {
      // Re-run the effect that writes the setting: the list is already here.
      setProviders((current) => (current ? [...current] : current))
      return
    }
    addJudge(worker)
  }

  // What this session's judge resolves to, and why it would not be used.
  // While the menu is open the trigger keeps the words it opened with: a
  // switch or pick inside it changes the choice, and a trigger that grew or
  // shrank under an open menu would move the menu with it.
  const shown = useRef(stored)
  if (!open) shown.current = stored
  const off = shown.current === JUDGE_OFF
  // The trigger's words; a narrow pane shows only the glyph, so the title says them too.
  // Following the settings shows the judge they name: which model decides is
  // what the toolbar is for; the list carries the Default designation.
  const effective = off ? undefined : (shown.current ?? settings?.provider)
  const effectiveEntry = providers?.find((entry) => entry.provider === effective)
  // The name of a judge that is not running (removed, or never started), or
  // of one that cannot answer while no other can either (the hosted default
  // that came without its key), would promise what nothing answers: the
  // trigger asks for one instead, and opens on the page that adds it.
  const noneAnswers = anyJudgeAnswers(providers, listError) === false
  const notRunning =
    providers !== null && !listError && effective !== undefined && (!effectiveEntry || (noneAnswers && !off))
  const choiceLabel = off
    ? 'No decision model'
    : notRunning
      ? 'Decision model'
      : shown.current
        ? judgeName(shown.current)
        : settings?.provider
          ? judgeName(settings.provider)
          : 'Default decision model'
  const accessibleChoice = off
    ? 'off'
    : notRunning
      ? 'none running'
      : shown.current
        ? judgeName(shown.current)
        : `default${settings?.provider ? ` (${judgeName(settings.provider)})` : ''}`
  const warning =
    !effective || !providers || listError
      ? null
      : noneAnswers
        ? 'No decision model can answer yet. Add one'
        : !effectiveEntry
          ? `${judgeName(effective)} is not running`
          : effectiveEntry.problem
            ? `${judgeName(effective)} is not configured: ${effectiveEntry.problem}`
            : null

  // Following the default without a warning, there is nothing to see in the
  // toolbar. What could not be read may hide a problem, so it stays. Until it
  // is read, what held last does: the control doesn't come and go in each chat.
  const read = providers !== null && settingsRead
  const defaultFine = read ? !warning && !listError && settings !== null : defaultWasFine
  const atDefault = stored === undefined && defaultFine
  // Not while the menu is open: its trigger would go from under it. Before the
  // paint, so a new chat doesn't show the control for a moment.
  useLayoutEffect(() => {
    // A chat's own choice says nothing about the default.
    if (read && stored === undefined) defaultWasFine = defaultFine
    if (!open) reportAtDefault?.(atDefault)
  }, [open, read, stored, defaultFine, atDefault, reportAtDefault])

  const registered = new Set((providers ?? []).map((entry) => entry.provider))
  const problems = new Map(
    (providers ?? []).flatMap((entry) => (entry.problem ? [[entry.provider, entry.problem] as const] : [])),
  )
  const targets = new Map(
    (providers ?? []).flatMap((entry) => {
      const target = providerTarget(entry)
      return target ? [[entry.provider, target] as const] : []
    }),
  )

  // The menu keeps Tab and typed keys for its own navigation; the pages are
  // forms and lists, so their keys stay theirs. Escape closes one layer, as
  // Back does: settings go back to the page that opened them, the add page
  // to the list, the list closes the menu.
  const keepKeys = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key !== 'Escape') {
      event.stopPropagation()
      return
    }
    if (page === 'judges') return
    event.preventDefault()
    event.stopPropagation()
    // Back to the row, not its Configure button: a focused icon button
    // opens its tooltip, and the next Escape would only close that.
    const origin = returnFocusRef.current
    const row = origin?.closest<HTMLElement>('.judge-ui-session-row')
    const option = row?.querySelector<HTMLElement>('[data-judge-option]')
    if (option) returnFocusRef.current = option
    back()
  }

  return (
    <span className="judge-ui-session-control">
      <DropdownMenu open={open} onOpenChange={onOpenChange}>
        <DropdownMenuTrigger
          className="judge-ui-session-trigger"
          data-warning={warning ? true : undefined}
          aria-label={`Decision model for this session: ${accessibleChoice}${warning ? `. ${warning}` : ''}`}
          title={warning ?? `Decision model for this session: ${choiceLabel}`}
        >
          {off ? (
            <span className="judge-ui-session-glyph" aria-hidden="true">
              <CircleOff size={16} aria-hidden />
            </span>
          ) : notRunning ? (
            // Asking for a judge, it wears no judge's logo: none was chosen.
            <JudgeMark />
          ) : (
            <JudgeMark provider={effective} />
          )}
          {warning ? <WarningDot /> : null}
          <span className="judge-ui-session-trigger-label">{choiceLabel}</span>
          <ChevronDown size={16} aria-hidden />
        </DropdownMenuTrigger>
        <DropdownMenuContent
          side="top"
          align="start"
          className="judge-ui-session-menu"
          data-page={page}
          aria-label="Decision model for this session"
        >
          {/* biome-ignore lint/a11y/noStaticElementInteractions: only keeps keys from the menu's own navigation */}
          <div ref={pagesRef} className="judge-ui-session-pages" onKeyDown={keepKeys}>
            <PickerPage page="judges" active={page === 'judges'}>
              <JudgesPanel
                providers={providers}
                settings={settings}
                stored={stored}
                listError={listError}
                onChoose={choose}
                onToggle={toggle}
                onConfigure={configure}
                onRemove={askRemove}
                onAdd={openAdd}
                empty={noneAnswers}
                help={
                  <IconButton
                    label="What is the decision model?"
                    tooltip={<JudgeHelp />}
                    tooltipSide="right"
                    className="judge-ui-session-help-button"
                  >
                    <Info size={16} strokeWidth={1.5} aria-hidden />
                  </IconButton>
                }
              />
            </PickerPage>
            <PickerPage page="add" active={page === 'add'}>
              <SubpageHeader
                title="Add a decision model"
                description="Decision workers from the workers registry."
                backRef={addBackRef}
                onBack={back}
              />
              {addShown ? (
                <AddJudgePanel
                  registered={registered}
                  adds={adds}
                  targets={targets}
                  problems={problems}
                  codex={codex}
                  onAdd={addJudge}
                  onConfigure={configure}
                  onUseCodex={answerWithCodex}
                />
              ) : null}
            </PickerPage>
            <PickerPage page="configure" active={page === 'configure'}>
              {shownConfiguring ? (
                <>
                  <SubpageHeader
                    title={shownConfiguring.title}
                    description={shownConfiguring.description}
                    backRef={configureBackRef}
                    backLabel={configureFrom === 'add' ? 'Back to Add a decision model' : undefined}
                    onBack={back}
                  />
                  {leaving ? (
                    <div className="judge-ui-session-discard" role="alert">
                      <span>Discard the changes you have not saved?</span>
                      <span className="judge-ui-session-discard-actions">
                        <Button variant="ghost" size="sm" onClick={() => setLeaving(null)}>
                          Keep editing
                        </Button>
                        <Button variant="pill" size="sm" onClick={() => leaving.run()}>
                          Discard
                        </Button>
                      </span>
                    </div>
                  ) : null}
                  {ConfigurationPanel ? (
                    <ConfigurationPanel
                      key={shownConfiguring.configurationId}
                      configurationId={shownConfiguring.configurationId}
                      onDirtyChange={setDirty}
                      onSaved={refresh}
                      className="judge-ui-session-settings"
                    />
                  ) : null}
                </>
              ) : null}
            </PickerPage>
          </div>
        </DropdownMenuContent>
      </DropdownMenu>
      <WorkerConfigurationDialog configurationId={settingsDialog} onClose={() => setSettingsDialog(null)} />
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(next) => {
          if (!next) setRemoving(null)
        }}
        title={removing ? `Remove ${removing.label}?` : 'Remove decision model?'}
        description={
          removing?.isDefault
            ? 'This decision model is the default: chats that follow it will have no decision model until another is chosen in Decision model settings. Its worker stops and leaves this project; you can add it again from Add a decision model.'
            : 'Its worker stops and leaves this project. You can add it again from Add a decision model.'
        }
        confirmLabel="Remove"
        busyLabel="Removing"
        tone="danger"
        onConfirm={() => (removing ? removeJudge(removing) : undefined)}
      />
    </span>
  )
}
