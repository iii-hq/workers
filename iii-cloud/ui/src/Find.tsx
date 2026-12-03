// The search and the filters of the pages that list things (Logs, and what the check found): one search field,
// the filter controls that sit beside it, and the count pills. A page brings its own rows.
import { Input, Select } from '@iii-dev/console-ui'
import { ListFilter, Search } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

/**
 * A search field. It says its text on Enter and on leaving the field (`live`: on every key), and follows `value`
 * when the page changes it (a filter taken off clears the field).
 */
export function FindField({
  label,
  placeholder,
  value,
  onCommit,
  live,
  small,
}: {
  label: string
  placeholder?: string
  value: string
  onCommit: (text: string) => void
  live?: boolean
  /** The header's size (28 tall) instead of the page's (36). */
  small?: boolean
}) {
  const [draft, setDraft] = useState(value)
  useEffect(() => setDraft(value), [value])
  const say = (text: string) => text.trim() !== value && onCommit(text.trim())
  return (
    <span className="iii-cloud-find" data-small={small ? '' : undefined}>
      <Search aria-hidden />
      <Input
        aria-label={label}
        placeholder={placeholder ?? label}
        value={draft}
        onChange={(t) => {
          setDraft(t)
          if (live) say(t)
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') say(draft)
        }}
        onBlur={() => say(draft)}
      />
    </span>
  )
}

/** A filter beside the search: its name in faint type, then the choice (a Select inside). `on`: it filters now. */
export function FilterSelect({
  label,
  value,
  options,
  onChange,
  on,
  bare,
  icon,
}: {
  label: string
  value: string
  options: { value: string; label: string }[]
  onChange: (v: string) => void
  on: boolean
  /** The name is left out of the sight (a phone's row of chips): it stays the control's own. */
  bare?: boolean
  /** Before the choice (the calendar of a time range). */
  icon?: ReactNode
}) {
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: the Select inside is the control; a bare span would lose the click-to-open
    <label className="iii-cloud-fsel" data-on={on || undefined}>
      {icon}
      {bare ? null : <span className="iii-cloud-faint">{label}</span>}
      <Select appearance="inline" showChevron aria-label={label} value={value} options={options} onChange={onChange} />
    </label>
  )
}

/** "Filters · 2": opens the row of filters under the search; the number is how many are on. */
export function FilterToggle({ open, n, onClick }: { open: boolean; n: number; onClick: () => void }) {
  return (
    <button type="button" className="iii-cloud-ftoggle" aria-expanded={open} onClick={onClick}>
      <ListFilter aria-hidden />
      {n ? `Filters · ${n}` : 'Filters'}
    </button>
  )
}

/** A count pill that narrows a list to one kind: "Warnings 6". */
export function FilterPill({
  on,
  count,
  onClick,
  children,
}: {
  on: boolean
  count: number
  onClick: () => void
  children: ReactNode
}) {
  return (
    <button type="button" className="iii-cloud-fpill" aria-pressed={on} onClick={onClick}>
      {children}
      <span>{count}</span>
    </button>
  )
}
