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

function useBankOptions(value: string | null) {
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
      label: 'Auto',
      title: 'This chat’s repository or folder bank, else the default bank',
    },
    ...banks.map((bank) => ({
      value: bank.name,
      label: bank.name,
      title: `${bank.memories} ${bank.memories === 1 ? 'memory' : 'memories'} · ${bank.rules} ${bank.rules === 1 ? 'rule' : 'rules'}`,
    })),
    ...(value && !known
      ? [
          {
            value,
            label: value,
            title: 'Set outside this ADE',
          },
        ]
      : []),
  ]
}

export function BankPicker({ value, onChange, disabled }: BankPickerProps) {
  const options = useBankOptions(value)

  // The same pill as the agent and permission pickers beside it: an icon to
  // fold to when the composer row runs out of room.
  return (
    <Select<string>
      value={value ?? AUTO}
      onChange={(next) => onChange(next === AUTO ? null : next)}
      disabled={disabled}
      aria-label="memory bank"
      leading={<Brain className="size-4" />}
      appearance="pill"
      className="max-w-40"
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
  const [auto, ...banks] = useBankOptions(value).map((option) => ({
    value: option.value,
    label: option.label,
    description: option.title,
  }))
  const list = {
    value: value ?? AUTO,
    disabled,
    onChange: (next: string) => onChange(next === AUTO ? null : next),
  }
  return (
    <div className={className}>
      <SheetOptionList {...list} options={[auto]} />
      {banks.length > 0 ? (
        <>
          <h3 className="mt-5 mb-2 px-0.5 text-body text-ink-faint">Banks</h3>
          <SheetOptionList {...list} options={banks} />
          <p className="mt-3 px-0.5 text-body text-pretty text-ink-faint">
            A bank’s rules go with every turn, and the memories that match your
            message.
          </p>
        </>
      ) : null}
    </div>
  )
}
