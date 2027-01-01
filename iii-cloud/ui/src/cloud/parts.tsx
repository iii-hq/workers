// The cloud's parts (canvas b00), small and presentational: no reads, no writes, no status. Every screen builds from
// these, so a screen says what it shows, not how it is drawn. Import as `import * as cl from '../cloud'`.
// Tokens are the console's; the look is the cloud's (css/cloud.css). Colour is never alone: a tone has a dot and a word.

import { Button, Eyebrow, PanelHeader, SegmentedControl, Panel as UiPanel } from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import type { ReactNode } from 'react'

/** The cloud's tones: ok (live, ready), warn (needs you), alert (failed), info (checking, deploying), idle (not deployed). */
export type CloudTone = 'ok' | 'warn' | 'alert' | 'info' | 'idle'

const cx = (...xs: (string | false | null | undefined)[]) => xs.filter(Boolean).join(' ')

/** A state dot on the cloud's tone; `ring` is the hollow one (not deployed). */
export const Dot = ({ tone = 'idle', ring }: { tone?: CloudTone; ring?: boolean }) => (
  <span className="cl-dot" data-tone={tone} data-ring={ring ? '' : undefined} aria-hidden />
)

/** A panel: a raised head band (mono-caps `title`, optional `count`, `end` at the right) over its body. `tone="warn"` is the Needs-you amber. */
export function Panel({
  title,
  count,
  after,
  end,
  tone,
  flush,
  foot,
  className,
  children,
  ...rest
}: {
  title?: ReactNode
  count?: ReactNode
  /** A line of 12 px meta after the title and its count ("the first row is the one to look at"). */
  after?: ReactNode
  end?: ReactNode
  tone?: 'warn'
  /** No padding in the body: rows and tables run to the edge. */
  flush?: boolean
  /** The paper band under the body: a line of 12 px meta (a count, a hint, a link). */
  foot?: ReactNode
  className?: string
  children?: ReactNode
  id?: string
  'aria-label'?: string
  'aria-busy'?: boolean | 'true'
  role?: string
}) {
  return (
    <UiPanel className={cx('cl-panel', className)} data-tone={tone} data-flush={flush ? '' : undefined} {...rest}>
      {title || end ? (
        <PanelHeader className="cl-panel-head">
          <span className="cl-panel-title">
            {tone === 'warn' ? <Dot tone="warn" /> : null}
            <Eyebrow>{title}</Eyebrow>
            {count !== undefined ? <Count tone={tone}>{count}</Count> : null}
            {after ? <span className="cl-panel-after">{after}</span> : null}
          </span>
          {end ? <span className="cl-panel-end">{end}</span> : null}
        </PanelHeader>
      ) : null}
      <div className="cl-panel-body">{children}</div>
      {foot ? <div className="cl-panel-foot">{foot}</div> : null}
    </UiPanel>
  )
}

/** A number or short word on a chip, at the end of a tab or a panel title; `tone="warn"` when it needs the person. */
export const Count = ({ tone, children }: { tone?: 'warn' | 'alert'; children: ReactNode }) => (
  // A zero needs nothing from the person: it stays neutral whatever the tone.
  <span className="cl-count" data-tone={String(children) === '0' ? undefined : tone}>
    {children}
  </span>
)

/** A small outlined mono-caps stamp (CHECK, DEPLOY, WARN, CURRENT); `tone` tints it. */
export const Stamp = ({ tone, children }: { tone?: CloudTone; children: ReactNode }) => (
  <span className="cl-stamp" data-tone={tone}>
    <Eyebrow>{children}</Eyebrow>
  </span>
)

/** A state for a table or a list: the dot and the word, no pill ("Live", "Failed", "Checking"). A pill is for beside a title. */
export const StateWord = ({ tone = 'idle', children }: { tone?: CloudTone; children: ReactNode }) => (
  <span className="cl-state">
    <Dot tone={tone} ring={tone === 'idle'} />
    {children}
  </span>
)

/** A state beside a page or panel title on a pill: a hairline, the dot and the word ("Live", "Asks you", "Failed", "Not deployed"). */
export const StatePill = ({ tone = 'idle', children }: { tone?: CloudTone; children: ReactNode }) => (
  <span className="cl-pill" data-tone={tone}>
    <Dot tone={tone} ring={tone === 'idle'} />
    {children}
  </span>
)

/** A plain chip for a name or a kind (database, api): mono on the code ground. */
export const Chip = ({ children }: { children: ReactNode }) => <span className="cl-chip">{children}</span>

/** A small facts pill with an optional icon before it (the folder, the branch). */
export const MetaPill = ({ icon, children }: { icon?: ReactNode; children: ReactNode }) => (
  <span className="cl-meta">
    {icon}
    {children}
  </span>
)

/** One environment of a project as a tile: dot and name, its number at the end, its state line under it. `onClick` makes it a button. */
export function EnvChip({
  name,
  number,
  line,
  tone = 'idle',
  onClick,
  disabled,
}: {
  name: string
  number?: string | number
  line: ReactNode
  tone?: CloudTone
  onClick?: () => void
  /** Stays a button (it keeps focus) but does nothing: `aria-disabled`. */
  disabled?: boolean
}) {
  const inner = (
    <>
      <span className="cl-envchip-top">
        <Dot tone={tone} ring={tone === 'idle'} />
        <span className="cl-envchip-name">{name}</span>
        {number !== undefined ? <span className="cl-envchip-num">{`#${number}`}</span> : null}
      </span>
      <span className="cl-envchip-line">{line}</span>
    </>
  )
  return onClick ? (
    <button
      type="button"
      className="cl-envchip"
      data-tone={tone}
      aria-disabled={disabled || undefined}
      onClick={disabled ? undefined : onClick}
    >
      {inner}
    </button>
  ) : (
    <span className="cl-envchip" data-tone={tone}>
      {inner}
    </span>
  )
}

/** A row of KPI cells, five across on a wide pane and two per row on a phone. */
export const KpiStrip = ({ children, label }: { children: ReactNode; label?: string }) => (
  <section className="cl-kpis" aria-label={label}>
    {children}
  </section>
)

/** One KPI: a mono-caps `label`, the `value` (20 px mono) with its `unit`, a line under it, and a `chart` (Bars) at the foot. */
export function Kpi({
  label,
  value,
  unit,
  sub,
  tone,
  chart,
}: {
  label: ReactNode
  value: ReactNode
  unit?: ReactNode
  sub?: ReactNode
  tone?: CloudTone
  chart?: ReactNode
}) {
  return (
    <div className="cl-kpi">
      <Eyebrow>{label}</Eyebrow>
      <span className="cl-kpi-value">
        {tone ? <Dot tone={tone} /> : null}
        {value}
        {unit ? <span className="cl-kpi-unit">{unit}</span> : null}
      </span>
      {sub ? <span className="cl-kpi-sub">{sub}</span> : null}
      {chart}
    </div>
  )
}

/** The Needs-you panel: amber, titled with its count, `hint` after the count ("the first row is the one to look at"), rows inside. */
export const NeedsYou = ({ count, hint, children }: { count: number; hint?: ReactNode; children: ReactNode }) => (
  <Panel tone="warn" title="Needs you" count={count} after={hint} flush aria-label="Needs you" role="region">
    {children}
  </Panel>
)

/** One row of Needs-you or any list of things to do: a tone dot, the `title` sentence, a mono `sub` line, and its one action at the end. */
export const NeedsRow = ({
  tone = 'warn',
  title,
  sub,
  action,
  onClick,
  disabled,
}: {
  tone?: CloudTone
  title: ReactNode
  sub?: ReactNode
  action?: ReactNode
  onClick?: () => void
  /** Stays a button (it keeps focus) but does nothing: `aria-disabled`. */
  disabled?: boolean
}) => {
  const body = (
    <>
      <Dot tone={tone} />
      <span className="cl-row-text">
        <span className="cl-row-title">{title}</span>
        {sub ? <span className="cl-row-sub">{sub}</span> : null}
      </span>
      {action ? <span className="cl-row-act">{action}</span> : null}
    </>
  )
  return onClick ? (
    <button
      type="button"
      className="cl-row"
      aria-disabled={disabled || undefined}
      onClick={disabled ? undefined : onClick}
    >
      {body}
    </button>
  ) : (
    <div className="cl-row">{body}</div>
  )
}

/** Pills that filter a list: each `options` entry with its count (`warn` tints it); `value` is the one on. */
export function FilterTabs<T extends string>({
  value,
  onChange,
  options,
  label,
  variant = 'chips',
}: {
  value: T
  onChange: (v: T) => void
  options: { value: T; label: string; count?: number; tone?: 'warn' | 'alert' }[]
  label: string
  /** `chips` (the cloud's FilterChips, over a list: Projects, Secrets); `line` (its FilterTabs: a status row on a hairline, Deployments, a panel head). */
  variant?: 'chips' | 'line'
}) {
  return (
    <fieldset className="cl-ftabs" data-variant={variant} aria-label={label}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          className="cl-ftab"
          aria-pressed={o.value === value}
          onClick={() => onChange(o.value)}
        >
          {o.label}
          {o.count !== undefined ? <Count tone={o.tone}>{o.count}</Count> : null}
        </button>
      ))}
    </fieldset>
  )
}

/** The console's SegmentedControl in the cloud's track: two or three choices of one thing. */
export function Segmented<T extends string>({
  value,
  onChange,
  options,
  label,
  mono,
}: {
  value: T
  onChange: (v: T) => void
  options: { value: T; label: string }[]
  label: string
  /** Geist Mono items: a range (1h, 24h, 7d). */
  mono?: boolean
}) {
  return (
    <SegmentedControl
      className={mono ? 'cl-seg cl-seg-mono' : 'cl-seg'}
      aria-label={label}
      value={value}
      onChange={onChange}
      options={options.map((o) => ({ ...o, icon: false as const }))}
    />
  )
}

/** The page's views (CLOUD-DESIGN §6): Chart / Table unless `options` name them (Health / Timeline, Console / Explore). */
export function ViewToggle<T extends string = 'chart' | 'table'>({
  value,
  onChange,
  options = [
    { value: 'chart', label: 'Chart' },
    { value: 'table', label: 'Table' },
  ] as unknown as { value: T; label: string }[],
}: {
  value: T
  onChange: (v: T) => void
  options?: { value: T; label: string }[]
}) {
  return <Segmented label="View" value={value} onChange={onChange} options={options} />
}

/** The window of a chart or a list: live, 1 h, 24 h, 7 d (or the `ranges` given). */
export const RangeToggle = <T extends string = 'live' | '1h' | '24h' | '7d'>({
  value,
  onChange,
  ranges = ['live', '1h', '24h', '7d'] as unknown as T[],
}: {
  value: T
  onChange: (v: T) => void
  ranges?: T[]
}) => (
  <Segmented
    mono
    label="Range"
    value={value}
    onChange={onChange}
    options={ranges.map((r) => ({ value: r, label: r }))}
  />
)

/** A row of dots, one per step or deployment (the stages of a pipeline, the last runs of an environment). */
export const Pips = ({ items, label }: { items: { tone: CloudTone; title?: string }[]; label?: string }) => (
  <span className="cl-pips" role="img" aria-label={label}>
    {items.map((p, i) => (
      <Dot key={i} tone={p.tone} ring={p.tone === 'idle'} />
    ))}
  </span>
)

/** Bars of a small chart (a day each): `values` are scaled to the tallest; `alert` marks the ones that failed. */
export function Bars({ values, alert = [], label }: { values: number[]; alert?: number[]; label?: string }) {
  const top = Math.max(1, ...values)
  return (
    <span className="cl-bars" role="img" aria-label={label}>
      {values.map((v, i) => (
        <span
          key={i}
          className="cl-bar"
          data-tone={alert.includes(i) ? 'alert' : undefined}
          style={{ height: `${Math.max(8, (v / top) * 100)}%` }}
        />
      ))}
    </span>
  )
}

/** Labelled facts in two columns (path, branch, your agent): `<Facts><Fact label="Path">…</Fact></Facts>`. */
export const Facts = ({ children }: { children: ReactNode }) => <dl className="cl-facts">{children}</dl>
export const Fact = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="cl-fact">
    <dt>
      <Eyebrow>{label}</Eyebrow>
    </dt>
    <dd>{children}</dd>
  </div>
)

/** The opened peek of a table row: columns side by side (a phone stacks them), then its actions. */
export const PeekColumns = ({ children }: { children: ReactNode }) => <div className="cl-peek">{children}</div>
export const PeekColumn = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="cl-peek-col">
    <Eyebrow>{label}</Eyebrow>
    {children}
  </div>
)
/** The row of buttons under a peek. */
export const PeekActions = ({ children }: { children: ReactNode }) => <div className="cl-peek-actions">{children}</div>

/**
 * One line of code or a command, mono on the code ground (a URL, a sha, a command to run). A text line carries its
 * Copy; `copy={false}` leaves it out, `copyLabel` is the button's accessible name (default "Copy <text>").
 */
export function CodeLine({
  children,
  copy = true,
  copyLabel,
}: {
  children: ReactNode
  copy?: boolean
  copyLabel?: string
}) {
  const text = typeof children === 'string' ? children : ''
  const flash = useCopyFlash(text, 3000)
  if (!copy || !text) return <code className="cl-code">{children}</code>
  return (
    <span className="cl-codeline">
      <code className="cl-code">{children}</code>
      <Button size="sm" variant="ghost" aria-label={copyLabel ?? `Copy ${text}`} onClick={flash.copy}>
        {flash.state === 'copied' ? 'Copied' : 'Copy'}
      </Button>
    </span>
  )
}

/** A page's head: `eyebrow` (mono caps), the 28 px `title` with its state `pill`, a `sub` line, and the page's `actions` at the end. */
export function PageHead({
  eyebrow,
  title,
  pill,
  sub,
  actions,
}: {
  eyebrow?: ReactNode
  title: ReactNode
  pill?: ReactNode
  sub?: ReactNode
  actions?: ReactNode
}) {
  return (
    <header className="cl-pagehead">
      <div className="cl-pagehead-text">
        {eyebrow ? <Eyebrow>{eyebrow}</Eyebrow> : null}
        <span className="cl-pagehead-title">
          <h2 tabIndex={-1}>{title}</h2>
          {pill}
        </span>
        {sub ? <span className="cl-pagehead-sub">{sub}</span> : null}
      </div>
      {actions ? <div className="cl-pagehead-actions">{actions}</div> : null}
    </header>
  )
}
