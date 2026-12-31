import { Brain } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { Select } from '@/components/ui/Select'
import { SheetOptionList } from '@/components/ui/SheetNavigation'
import { listBanks, type MemoryBank } from '@/lib/memory'

/**
 * In-chat memory bank picker — the "which memory am I using" control.
 * Writing blogs? Pick the blog bank and its style rules + memories feed
 * every turn. Switch to coding and a different memory applies. Selecting
 * `auto` lets the memory worker pick: the bank of the chat's repository or
 * directory (the default bank's rules and memories about the user read
 * under it), else the default bank. Lives next
 * to the composer as one compact dropdown and commits through session
 * metadata (`memory_bank`), so it applies to the NEXT turn immediately. A
 * mid-conversation switch arrives as an appended override (memory never
 * edits a running session's system prompt): the earlier bank's section and
 * recalled memories stay visible in the transcript, so only a new
 * conversation keeps two banks' contexts fully apart.
 */

interface BankPickerProps {
  /** Bank for THIS conversation; null = auto (the worker picks). */
  value: string | null
  onChange: (next: string | null) => void
  disabled?: boolean
}

const AUTO = '(auto)'

function useBankOptions(value: string | null, conciseLabels: boolean) {
  const [banks, setBanks] = useState<MemoryBank[]>([])

  useEffect(() => {
    let cancelled = false
    void listBanks()
      .then((next) => {
        if (!cancelled) setBanks(next)
      })
      .catch(() => {})
    return () => {
      cancelled = true
    }
  }, [])

  const known = banks.some((bank) => bank.name === value)
  return [
    {
      value: AUTO,
      label: conciseLabels ? 'Auto' : 'memory: auto',
      title:
        "let the memory worker pick: this chat's repository or directory bank, else the default bank",
    },
    ...banks.map((bank) => ({
      value: bank.name,
      label: conciseLabels ? bank.name : `memory: ${bank.name}`,
      title: `${bank.memories} memories · ${bank.rules} rules — rules + recalled memories from this bank feed every turn`,
    })),
    ...(value && !known
      ? [
          {
            value,
            label: conciseLabels ? value : `memory: ${value}`,
            title: 'set outside this ADE',
          },
        ]
      : []),
  ]
}

export function BankPicker({ value, onChange, disabled }: BankPickerProps) {
  const options = useBankOptions(value, true)

  // The same pill as the agent and permission pickers beside it: an icon to
  // fold to when the composer row runs out of room.
  return (
    <Select<string>
      value={value ?? AUTO}
      onChange={(next) => onChange(next === AUTO ? null : next)}
      disabled={disabled}
      aria-label="memory bank"
      leading={
        <span className="flex items-center gap-1.5">
          <Brain className="size-4" />
          <span
            data-slot="select-label"
            data-memory-word
            className="text-ink-faint"
          >
            Memory:
          </span>
        </span>
      }
      appearance="pill"
      className="max-w-56"
      options={options}
    />
  )
}

interface BankPickerPanelProps {
  value: string | null
  onChange: (next: string | null) => void
  disabled?: boolean
  className?: string
}

/** Inline memory-bank choices for an existing navigable sheet. */
export function BankPickerPanel({
  value,
  onChange,
  disabled,
  className,
}: BankPickerPanelProps) {
  const options = useBankOptions(value, true)
  return (
    <SheetOptionList
      value={value ?? AUTO}
      disabled={disabled}
      className={className}
      onChange={(next) => onChange(next === AUTO ? null : next)}
      options={options.map((option) => ({
        value: option.value,
        label: option.label,
        description: option.title,
      }))}
    />
  )
}
