import { useId } from 'react'
import { Switch } from '@/components/shadcn/switch'
import * as W from '@/lib/agent-registry-words'
import type { InstalledVersion } from '@/lib/backend/acp-registry'

export function AgentUpdates({
  name,
  version,
  enabled,
  note,
  busy,
  onChange,
}: {
  name: string
  version: InstalledVersion
  enabled: boolean
  note: string | null
  busy: boolean
  onChange: (enabled: boolean) => void
}) {
  const warning = useId()
  const { installedAt, updatedFrom } = version
  const when = installedAt === null ? null : new Date(installedAt)
  return (
    <div className="mt-2 flex flex-col gap-1">
      {updatedFrom && when && Number.isFinite(when.getTime()) ? (
        <time dateTime={when.toISOString()}>
          {W.updatedFrom(updatedFrom, when.toLocaleString())}
        </time>
      ) : null}
      {note ? <span role="status">{note}</span> : null}
      <div className="flex items-center gap-2 font-medium text-foreground">
        <Switch
          aria-label={`${W.UPDATE_BY_ITSELF} – ${name}`}
          aria-describedby={warning}
          data-agent-confirm={
            enabled ? undefined : `Lets ${name} update by itself`
          }
          checked={enabled}
          disabled={busy}
          onCheckedChange={onChange}
        />
        {W.UPDATE_BY_ITSELF}
      </div>
      <span id={warning}>{W.UPDATE_RISK}</span>
    </div>
  )
}
