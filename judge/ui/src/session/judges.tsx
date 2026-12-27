import { Button, IconButton, Switch } from '@iii-dev/console-ui'
import { Check, Plus, Scale, Search, Settings2, Trash2 } from '@iii-workers/icons'
import { type CSSProperties, type KeyboardEvent, type ReactNode, useEffect, useId, useRef, useState } from 'react'
import type { JudgeProvider, JudgeSettings } from './engine'
import { judgeMarkImage } from './marks'

/** About four judge rows: a filter never opens a shorter list. */
const MIN_FILTER_LIST_HEIGHT = 200
const FILTER_KEYS = ['ArrowDown', 'ArrowUp', 'Home', 'End', 'Enter', 'Escape']
/** Under this many choices a filter is clutter: the eye finds a row faster. */
const FILTER_FROM = 6

/**
 * The session value that turns the judge off: the hub answers it as "no
 * judge" without forwarding, and every caller carries on as it does when no
 * judge is deployed (`judge_contract::OFF_PROVIDER`).
 */
export const JUDGE_OFF = 'off'

/**
 * The judges the registry publishes, by provider id, as people know them: the
 * worker is `judge-typesafe`, the model is Jev. A provider the list does not
 * know shows its id. The same names as the setup wizard's Judge step.
 */
const JUDGE_NAMES: Record<string, { name: string; summary: string; runs: string }> = {
  typesafe: { name: 'Jev', summary: 'TypeSafe’s hosted decision model', runs: 'Uses a TypeSafe API key' },
  openai: { name: 'Decisions', summary: 'OpenAI’s hosted Decisions API', runs: 'Uses an OpenAI API key' },
  clef: {
    name: 'Clef',
    summary: 'Cloudflare’s model, on this machine',
    runs: 'GPU recommended · downloads a 6.5 GB model once',
  },
  laya: { name: 'Laya', summary: 'Small models, on this machine', runs: 'CPU is enough · downloads small models once' },
  decider: {
    name: 'Decider',
    summary: 'A larger model, on this machine',
    runs: 'GPU recommended · downloads its model once',
  },
  semif: { name: 'SemIf', summary: 'An open model, on this machine', runs: 'CPU or GPU · downloads a 4B model once' },
}

/** `Jev` for `typesafe`; the id itself for a judge the list does not know. */
export function judgeName(provider: string): string {
  return JUDGE_NAMES[provider]?.name ?? provider
}

/** One line on what a judge is, for the registry page; `undefined` when unknown. */
export function judgeSummary(provider: string): string | undefined {
  return JUDGE_NAMES[provider]?.summary
}

/** What a decision model needs — the key it uses, or what it downloads — as the setup wizard says it. */
export function judgeRuns(provider: string): string | undefined {
  return JUDGE_NAMES[provider]?.runs
}

/** What the OpenAI judge needs when Codex is signed in here: nothing to paste. */
export const CODEX_RUNS = 'Uses your ChatGPT plan, through your Codex sign-in'

/**
 * Whether any judge can answer: `null` while the list is not read (or the
 * read failed), so nothing is claimed before it is known.
 */
export function anyJudgeAnswers(providers: JudgeProvider[] | null, listError: string | null): boolean | null {
  if (providers === null || listError) return null
  return providers.some((entry) => !entry.problem)
}

/** One worker's settings, opened on the picker's settings page. */
export interface ConfigureTarget {
  configurationId: string
  title: string
  description: string
}

/** A decision worker the picker can take out of the project. */
export interface RemoveTarget {
  provider: string
  /** Its compose entry: `judge-<provider>`. */
  worker: string
  label: string
  /** The judge settings' default: chats following it lose their judge. */
  isDefault: boolean
}

/** The compose entry a registered judge runs as; the hub itself never. */
function workerOf(entry: JudgeProvider): string {
  return /^judge-[a-z0-9-]+$/.test(entry.worker) ? entry.worker : `judge-${entry.provider}`
}

interface JudgeRow {
  /**
   * Stable and selector-safe: `default`, `off`, or `provider-<name>` (its
   * own namespace, so a provider named `default` never collides).
   */
  id: string
  /** What choosing it writes to the session; `undefined` = Default. */
  value: string | undefined
  /**
   * The provider the row stands for, when it writes `undefined`: the judge
   * settings' default, which this row carries as a designation rather than
   * a second entry.
   */
  provider?: string
  /** Carries the "Default" designation: the judge settings' provider. */
  isDefault?: boolean
  mark: ReactNode
  label: string
  /** One quiet line under the name: the designation, the model, or what is wrong. */
  description?: string
  /** The description says why this choice would not be used. */
  warning?: boolean
  /** The full reason behind a warning, with its fix. */
  reason?: string
  configure?: ConfigureTarget
  remove?: RemoveTarget
}

/**
 * A judge's mark, as the model picker shows a provider's: its logo (painted
 * as a mask, in the brand's colour where it has one), the scales for a judge
 * without one.
 */
export function JudgeMark({ provider }: { provider?: string }) {
  const image = judgeMarkImage(provider)
  if (image) {
    return (
      <span className="judge-ui-session-glyph" aria-hidden="true">
        <span
          className="judge-ui-session-mark-image"
          style={{ '--judge-mark': image.mask, ...(image.color ? { color: image.color } : {}) } as CSSProperties}
        />
      </span>
    )
  }
  return (
    <span className="judge-ui-session-glyph" aria-hidden="true">
      <Scale size={16} aria-hidden />
    </span>
  )
}

/** A 6px amber dot before the words that say why a decision model would not answer. */
export function WarningDot() {
  return <span className="judge-ui-session-dot" aria-hidden="true" />
}

export function providerTarget(provider: JudgeProvider): ConfigureTarget | undefined {
  return provider.configurationId
    ? {
        configurationId: provider.configurationId,
        title: judgeName(provider.provider),
        description: `Credentials, model and limits of ${provider.worker}.`,
      }
    : undefined
}

export function settingsTarget(settings: JudgeSettings): ConfigureTarget {
  return {
    configurationId: settings.configurationId,
    title: 'Decision model settings',
    description: 'The default decision model and how local decision models load.',
  }
}

/** What is wrong, in the words of the fix: the engine's reason is the title. */
function problemLabel(problem: string): string {
  return /api key/i.test(problem) ? 'Needs an API key' : 'Not configured'
}

/**
 * The picker's choices, one flat list: the judge settings' provider first,
 * carrying the Default designation (choosing it writes nothing, so the
 * session follows the settings), then every other running judge with the
 * model its settings name. Only with no default set does a bare Default row
 * stand in. Off is the switch above the list, not a row.
 */
function judgeRows(
  providers: JudgeProvider[] | null,
  settings: JudgeSettings | null,
  stored: string | undefined,
): JudgeRow[] {
  const running = new Map((providers ?? []).map((entry) => [entry.provider, entry]))
  const fallback = settings?.provider
  // A judge that cannot answer (the hub's built-in Jev with no key) is not a
  // choice: nobody picked it. It stays listed only as the default or as this
  // chat's pick, where its warning says what to fix; Add a judge offers its key.
  const names = [...running.keys()].filter(
    (name) => name !== JUDGE_OFF && (!running.get(name)?.problem || name === stored || name === fallback),
  )
  if (stored && stored !== JUDGE_OFF && providers && !running.has(stored)) names.push(stored)

  const providerRow = (name: string, isDefault: boolean): JudgeRow => {
    const entry = running.get(name)
    // The default judge's state is unknown until the first listing answers;
    // every other row only exists because a listing named it.
    const unknown = isDefault && !providers
    const warning = !unknown && (!entry || Boolean(entry.problem))
    const state = unknown
      ? undefined
      : !entry
        ? 'Not running'
        : entry.problem
          ? problemLabel(entry.problem)
          : // A model named like its judge ("laya") says nothing the title does not.
            entry.model && entry.model.toLowerCase() !== name.toLowerCase()
            ? entry.model
            : undefined
    return {
      id: isDefault ? 'default' : `provider-${name}`,
      value: isDefault ? undefined : name,
      provider: isDefault ? name : undefined,
      isDefault,
      mark: <JudgeMark provider={name} />,
      label: judgeName(name),
      description: [isDefault ? 'Default' : undefined, state].filter(Boolean).join(' · ') || undefined,
      warning,
      reason: unknown
        ? undefined
        : !entry
          ? `${judgeName(name)} is not running`
          : entry.problem
            ? `Not configured: ${entry.problem}`
            : undefined,
      configure: entry ? providerTarget(entry) : undefined,
      remove: entry ? { provider: name, worker: workerOf(entry), label: judgeName(name), isDefault } : undefined,
    }
  }

  const head: JudgeRow = fallback
    ? providerRow(fallback, true)
    : {
        id: 'default',
        value: undefined,
        isDefault: true,
        mark: <JudgeMark />,
        label: 'Default',
        description: 'From decision model settings',
      }
  return [
    head,
    ...names
      .filter((name) => name !== fallback)
      .sort()
      .map((name) => providerRow(name, false)),
  ]
}

export interface JudgesPanelProps {
  /** `null` until the first listing answers. */
  providers: JudgeProvider[] | null
  settings: JudgeSettings | null
  /** The session's choice; `undefined` = Default. */
  stored: string | undefined
  listError: string | null
  onChoose(value: string | undefined): void
  /** The switch: off writes `off`, on returns the session to Default. */
  onToggle(on: boolean): void
  onConfigure(target: ConfigureTarget): void
  /** Take a judge's worker out of the project, after asking. */
  onRemove?(target: RemoveTarget): void
  onAdd(): void
  /** Beside the head's title: what a decision model is (a hover card). */
  help?: ReactNode
  /**
   * No judge can answer (none running, or only the hosted default that came
   * without its key): the list is an empty state whose one button adds one.
   */
  empty?: boolean
}

/**
 * The first page, laid out like the agent picker beside it: a quiet head
 * naming what this is and when a choice applies; the rows; a filter once
 * there are enough rows to need one (arrows move, Enter picks); and a foot
 * with the judge settings and the way to add a judge.
 */
export function JudgesPanel({
  providers,
  settings,
  stored,
  listError,
  onChoose,
  onToggle,
  onConfigure,
  onRemove,
  onAdd,
  help,
  empty = false,
}: JudgesPanelProps) {
  const listId = useId()
  const off = stored === JUDGE_OFF
  // Turned off, the chat has decided it wants none: no call to add one.
  const showEmpty = empty && !off
  const [filter, setFilter] = useState('')
  // `null` follows the session's choice; typing or hovering pins a row.
  const [activeIndex, setActiveIndex] = useState<number | null>(null)
  // The list's height when filtering began: matches scroll inside it, so the
  // menu never jumps as the filter narrows or widens them.
  const [heldListHeight, setHeldListHeight] = useState<number | null>(null)
  const listRef = useRef<HTMLDivElement>(null)

  const rows = judgeRows(providers, settings, stored)
  const showFilter = rows.length >= FILTER_FROM
  const words = showFilter ? filter.toLowerCase().split(/\s+/).filter(Boolean) : []
  const visible = rows.filter((row) => {
    if (words.length === 0) return true
    const hay = `${row.label} ${row.description ?? ''} ${row.value ?? row.provider ?? 'default'}`.toLowerCase()
    return words.every((word) => hay.includes(word))
  })
  // The default judge's row is the session's choice both when the session
  // follows the settings and when it names that judge itself.
  const isChosen = (row: JudgeRow) => row.value === stored || (row.provider !== undefined && row.provider === stored)
  const selectedIndex = visible.findIndex(isChosen)
  const resolvedIndex = activeIndex ?? Math.max(0, selectedIndex)
  const active = visible[Math.min(resolvedIndex, visible.length - 1)]
  const optionId = (row: JudgeRow) => `${listId}-${row.id}`

  useEffect(() => {
    if (!active) return
    document.getElementById(optionId(active))?.scrollIntoView?.({ block: 'nearest' })
  }, [active, optionId])

  const onFilterKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    // The menu would take every key for its own navigation; Escape reaches
    // it only once the filter is empty, to close the picker.
    if (event.key !== 'Escape' || filter !== '') event.stopPropagation()
    if (!FILTER_KEYS.includes(event.key)) return
    if (event.key === 'Escape') {
      if (filter === '') return
      event.preventDefault()
      setFilter('')
      setActiveIndex(null)
      return
    }
    event.preventDefault()
    if (event.key === 'Enter') {
      if (active) onChoose(active.value)
      return
    }
    if (visible.length === 0) return
    if (event.key === 'Home' || event.key === 'End') {
      setActiveIndex(event.key === 'Home' ? 0 : visible.length - 1)
      return
    }
    const step = event.key === 'ArrowDown' ? 1 : -1
    setActiveIndex((Math.min(resolvedIndex, visible.length - 1) + step + visible.length) % visible.length)
  }

  return (
    <>
      <div className="judge-ui-session-head">
        <span className="judge-ui-session-head-lead">
          <span className="judge-ui-session-head-title">Decision model</span>
          {help}
        </span>
        <span className="judge-ui-session-head-note">Applies from the next turn</span>
      </div>
      {/* Off is a switch, not a choice among judges: off, the agent decides
          on its own; on, the chat follows its choice below (Default until it
          picks one). */}
      {/* One label around the words and the switch: the console's switch
          keeps its own ids, so `for` cannot reach it, but a click anywhere on
          the row still lands on it. */}
      <label className="judge-ui-session-toggle" data-off={off || undefined}>
        <span className="judge-ui-session-toggle-copy">
          <span className="judge-ui-session-option-label">Use in this chat</span>
          <span className="judge-ui-session-option-description">
            {off ? 'Off: the agent decides on its own' : 'On: answers the agent’s small questions'}
          </span>
        </span>
        <Switch
          checked={!off}
          aria-label="Decision model for this chat"
          onChange={(event) => onToggle(event.currentTarget.checked)}
        />
      </label>
      {showEmpty ? (
        <div className="judge-ui-session-emptystate" role="status">
          <span className="judge-ui-session-emptystate-media" aria-hidden="true">
            <Scale size={16} aria-hidden />
          </span>
          <span className="judge-ui-session-emptystate-title">No decision model yet</span>
          <span className="judge-ui-session-emptystate-description">
            A decision model is a small, fast model that answers the agent’s little decisions: which function to call,
            how to fix a broken call, what to click on a page.
          </span>
          <Button variant="primary" size="sm" data-judge-add onClick={onAdd}>
            <Plus size={16} aria-hidden />
            Add a decision model
          </Button>
        </div>
      ) : null}
      {showFilter && !showEmpty ? (
        <div className="judge-ui-session-filter">
          <Search size={16} aria-hidden />
          <input
            type="search"
            value={filter}
            onChange={(event) => {
              const next = event.target.value
              if (words.length === 0 && next.trim() !== '') {
                setHeldListHeight(Math.max(listRef.current?.offsetHeight ?? 0, MIN_FILTER_LIST_HEIGHT))
              }
              setFilter(next)
              setActiveIndex(0)
            }}
            onKeyDown={onFilterKeyDown}
            // biome-ignore lint/a11y/noAutofocus: the menu opened to pick a judge; typing is the fastest way to one
            autoFocus
            placeholder="Filter decision models"
            aria-label="Filter decision models"
            role="combobox"
            aria-expanded="true"
            aria-controls={listId}
            aria-activedescendant={active ? optionId(active) : undefined}
            autoCapitalize="none"
            autoCorrect="off"
            autoComplete="off"
            spellCheck={false}
          />
        </div>
      ) : null}
      <div
        ref={listRef}
        hidden={showEmpty}
        className="judge-ui-session-list"
        style={words.length > 0 && heldListHeight != null ? { flex: '0 1 auto', height: heldListHeight } : undefined}
      >
        {/* With the filter, the rows are its listbox: the field keeps focus
            and points at the active option (`aria-activedescendant`), and
            each option says whether it is the session's choice. Without
            it they are plain toggle buttons reached by Tab. A row's
            settings button stays a Tab stop either way. */}
        <div
          id={listId}
          className="judge-ui-session-options"
          data-off={off || undefined}
          role={showFilter ? 'listbox' : undefined}
          aria-label={showFilter ? 'Decision models' : undefined}
        >
          {visible.map((row) => {
            const selected = isChosen(row)
            const tip = row.reason ? (
              <span className="judge-ui-session-tip">
                <span>{row.reason}</span>
                {row.configure ? <span className="judge-ui-session-tip-action">Configure {row.label}</span> : null}
              </span>
            ) : undefined
            return (
              <div key={row.id} className="judge-ui-session-row" role={showFilter ? 'none' : undefined}>
                <button
                  id={optionId(row)}
                  data-judge-option={row.provider ?? row.value ?? 'default'}
                  type="button"
                  className="judge-ui-session-option"
                  role={showFilter ? 'option' : undefined}
                  aria-selected={showFilter ? selected : undefined}
                  aria-pressed={showFilter ? undefined : selected}
                  tabIndex={showFilter ? -1 : undefined}
                  data-selected={selected || undefined}
                  data-highlighted={row === active || undefined}
                  data-warning={row.warning || undefined}
                  title={row.reason}
                  onClick={() => onChoose(row.value)}
                  onMouseEnter={() => setActiveIndex(visible.indexOf(row))}
                >
                  {row.mark}
                  <span className="judge-ui-session-option-copy">
                    <span className="judge-ui-session-option-label">{row.label}</span>
                    {row.description ? (
                      <span className="judge-ui-session-option-description">
                        {row.warning ? <WarningDot /> : null}
                        {row.description}
                      </span>
                    ) : null}
                  </span>
                  <span className="judge-ui-session-option-check" aria-hidden="true">
                    {selected ? <Check size={16} aria-hidden /> : null}
                  </span>
                </button>
                {row.configure ? (
                  <IconButton
                    label={`Configure ${row.label}`}
                    // A warning's whole reason rides on the settings button's
                    // tooltip, so the keyboard reaches it, not only a pointer.
                    tooltip={tip}
                    tooltipSide="left"
                    variant="ghost"
                    className="judge-ui-session-row-configure"
                    onClick={() => row.configure && onConfigure(row.configure)}
                  >
                    <Settings2 size={16} aria-hidden />
                  </IconButton>
                ) : null}
                {row.remove && onRemove ? (
                  <IconButton
                    risky={false}
                    label={`Remove ${row.label}`}
                    tooltipSide="left"
                    variant="ghost"
                    className="judge-ui-session-row-configure judge-ui-session-row-remove"
                    onClick={() => row.remove && onRemove(row.remove)}
                  >
                    <Trash2 size={16} aria-hidden />
                  </IconButton>
                ) : null}
              </div>
            )
          })}
        </div>
        {visible.length === 0 && words.length > 0 ? (
          <p className="judge-ui-session-empty">No decision model matches “{filter.trim()}”.</p>
        ) : null}
        {providers === null && words.length === 0 ? (
          <p className="judge-ui-session-empty" role="status">
            Checking decision models
          </p>
        ) : null}
        {providers !== null && providers.length === 0 && words.length === 0 ? (
          <p className="judge-ui-session-empty">No decision model running. Add one from the registry.</p>
        ) : null}
        {listError ? (
          <p className="judge-ui-session-empty" role="alert">
            Could not list decision models: {listError}
          </p>
        ) : null}
      </div>
      <div className="judge-ui-session-foot">
        {settings ? (
          <button
            type="button"
            className="judge-ui-session-foot-action"
            aria-label="Decision model settings"
            onClick={() => onConfigure(settingsTarget(settings))}
          >
            <Settings2 size={16} aria-hidden />
            Settings
          </button>
        ) : (
          <span />
        )}
        {showEmpty ? null : (
          <button type="button" className="judge-ui-session-foot-action" data-judge-add onClick={onAdd}>
            <Plus size={16} aria-hidden />
            Add a decision model
          </button>
        )}
      </div>
    </>
  )
}
