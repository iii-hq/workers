// The search and the filters of the pages that list things (Logs, and what the check found): one search field,
// and the filter controls that sit beside it. A page brings its own rows.
import { SearchField, Select } from '@iii-dev/console-ui'
import { ListFilter } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'

/**
 * The console's SearchField that says its text on Enter and on leaving the field (the pages that list lines),
 * and follows `value` when the page changes it (a filter taken off clears the field). A page that reads every key
 * uses SearchField itself.
 */
export function FindField({
  label,
  placeholder,
  value,
  onCommit,
}: {
  label: string
  placeholder?: string
  value: string
  onCommit: (text: string) => void
}) {
  const [draft, setDraft] = useState(value)
  useEffect(() => setDraft(value), [value])
  const say = (text: string) => text.trim() !== value && onCommit(text.trim())
  return (
    <SearchField
      className="iii-cloud-find"
      aria-label={label}
      placeholder={placeholder ?? label}
      value={draft}
      onChange={setDraft}
      onKeyDown={(e) => {
        if (e.key === 'Enter') say(draft)
      }}
      onBlur={() => say(draft)}
    />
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
