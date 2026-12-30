/**
 * Under the picker's rows: what a harness needs before its models can be
 * picked, or that there is nothing to show.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Button } from '@/components/shadcn/button'
import { useChosenLook } from '@/lib/model-picker-look'
import { cn } from '@/lib/utils'
import type { ProviderInstanceEntry } from './lib/instances'
import type { ProviderInstanceId } from './lib/types'
import { ComboboxEmpty } from './ui/combobox'

export function ModelPickerProviderNotices({
  setupEntries,
  isLoading,
  emptyLabel,
  onOpenProviderSetup,
}: {
  setupEntries: ReadonlyArray<ProviderInstanceEntry>
  isLoading: boolean
  emptyLabel: string
  onOpenProviderSetup: ((instanceId: ProviderInstanceId) => void) | undefined
}) {
  const { look } = useChosenLook()
  if (setupEntries.length === 0)
    return (
      <ComboboxEmpty className="empty:h-0">
        {isLoading ? 'Loading models…' : emptyLabel}
      </ComboboxEmpty>
    )
  return (
    <div className={cn(
        'max-h-44 shrink-0 overflow-y-auto',
        look.classes.notices,
      )}>
      {setupEntries.map((entry) => (
        <div
          key={entry.instanceId}
          data-provider-setup={entry.instanceId}
          className="px-1 py-1.5 text-xs leading-snug"
        >
          <p className="line-clamp-3 text-ink-faint">
            {entry.snapshot.message}
          </p>
          <Button
            type="button"
            variant="secondary"
            size="xs"
            className="mt-2"
            onClick={() => onOpenProviderSetup?.(entry.instanceId)}
          >
            {setupEntries.length > 1
              ? `Set up ${entry.displayName}`
              : (entry.snapshot.setupLabel ?? 'Open harness settings')}
          </Button>
        </div>
      ))}
    </div>
  )
}
