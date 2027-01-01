import {
  Badge,
  Button,
  type ConfigFormProps,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  type Host,
  IconButton,
  type SecretKeyFieldProps,
  SettingsSection,
  StatusDot,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import {
  AndroidIcon,
  AppleIcon,
  type Offer,
  type Remote,
  type SourceKind,
  useLocalOffers,
  useRemote,
} from '@iii-workers/device-ui'
import { ChevronDown, Ellipsis, Plus } from '@iii-workers/icons'
import { type ComponentType, useMemo, useState } from 'react'
import { type Checked, SettingsApi } from './api'
import { SourceEditor } from './SourceEditor'
import {
  describe,
  type Entry,
  entryOf,
  KINDS,
  newSource,
  type Saved,
  sourcesOf,
  textOf,
  withoutSource,
  withSource,
} from './settings'

/* T3 Code's "Device sources" (DeviceSourcesSettings.tsx, MIT, Copyright (c)
   2026 T3 Tools Inc.), for one server and with the console's own parts. */

const LABELS: Record<SourceKind, { menu: string; badge: string }> = {
  ssh: { menu: 'Machine over SSH', badge: 'SSH' },
  expo: { menu: 'Expo Simulators', badge: 'Expo' },
  simlock: { menu: 'Simlock pool', badge: 'Simlock' },
}

interface Status {
  tone: 'pending' | 'warning' | 'error'
  text: string
  retry?: () => void
}

/** What a source is doing, when it isn't simply working. */
function statusOf(entry: Entry, remote: Remote): Status | null {
  const id = textOf(entry.id)
  const source = remote.listed.sources.find((one) => one.id === id)
  if (!remote.installed) return null
  if (!source) return { tone: 'warning', text: 'Not saved yet' }
  if (source.problem) return { tone: 'error', text: source.problem }
  if (source.may_still_cost) return { tone: 'warning', text: 'A closed session may still be running and cost money' }
  if (source.reconnecting) return { tone: 'pending', text: 'Reconnecting' }
  const why = remote.problems[id]
  if (why) return { tone: 'error', text: why, retry: remote.askAgain }
  return remote.asking && !remote.models.some((model) => model.source === id)
    ? { tone: 'pending', text: 'Starting' }
    : null
}

/** The platforms of a source: by what it has. */
function offersOf(entry: Entry, remote: Remote): Offer[] {
  const id = textOf(entry.id)
  const has = remote.models.filter((model) => model.source === id && !model.unavailable)
  if (has.length === 0) return []
  return (['ios', 'android'] as const).map((platform) => {
    return has.some((model) => model.platform === platform) ? { platform } : { platform, missing: 'It has none.' }
  })
}

export function createSourcesForm(host: Host, SecretField?: ComponentType<SecretKeyFieldProps>) {
  return function SourcesForm({ value, onChange }: ConfigFormProps) {
    const api = useMemo(() => new SettingsApi(host.iii), [])
    const remote = useRemote(host)
    const local = useLocalOffers(host)
    const [editing, setEditing] = useState<{ kind: SourceKind; entry: Entry; before: Entry | null } | null>(null)
    const [tested, setTested] = useState<Record<string, Checked | 'asking'>>({})
    const sources = sourcesOf(value)

    const test = async (id: string) => {
      setTested((all) => ({ ...all, [id]: 'asking' }))
      const result = await api.test(id).catch((error): Checked => ({ ok: false, why: errorMessage(error) }))
      setTested((all) => ({ ...all, [id]: result }))
      remote.askAgain()
    }
    const removed = editing?.before != null && withSource(value, editing.kind, editing.entry, editing.before) === null

    const row = (saved: Saved) => {
      const { kind, entry } = saved
      const id = textOf(entry.id)
      const name = textOf(entry.name) || id
      const result = tested[id]
      const status: Status | null =
        result === 'asking' ? { tone: 'pending', text: 'Testing connection' } : statusOf(entry, remote)
      const known = remote.listed.sources.some((one) => one.id === id)
      return (
        <SourceRow
          key={`${kind}/${saved.index}/${id}`}
          name={name}
          badge={LABELS[kind].badge}
          description={describe(kind, entry)}
          status={status}
          told={result && result !== 'asking' && result.ok ? 'It answers.' : undefined}
          offers={(result !== 'asking' && result?.platforms) || offersOf(entry, remote)}
          actions={
            <>
              <Button variant="secondary" size="sm" onClick={() => setEditing({ kind, entry, before: entry })}>
                Edit
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <IconButton label={`More for ${name}`}>
                    <Ellipsis size={16} aria-hidden />
                  </IconButton>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem disabled={!known} onSelect={() => void test(id)}>
                    Test connection
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    className="devices-ui-remove"
                    onSelect={() => onChange(withoutSource(value, saved))}
                  >
                    Remove
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </>
          }
        />
      )
    }

    return (
      <div className="devices-ui-config">
        <SettingsSection
          title="Device sources"
          action={
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant="secondary" size="sm">
                  <Plus size={16} aria-hidden /> Add source <ChevronDown size={16} aria-hidden />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {KINDS.map((kind) => (
                  <DropdownMenuItem
                    key={kind}
                    onSelect={() => setEditing({ kind, entry: newSource(kind), before: null })}
                  >
                    {LABELS[kind].menu}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          }
        >
          <div className="devices-ui-sources">
            <SourceRow
              name="Local simulators"
              description="Simulators and emulators installed on this server's own machine."
              status={null}
              offers={local}
            />
            {sources.map(row)}
          </div>
        </SettingsSection>
        {editing ? (
          <SourceEditor
            key={textOf(editing.entry.id) || editing.kind}
            api={api}
            kind={editing.kind}
            entry={editing.entry}
            settings={entryOf(value)}
            removed={removed}
            SecretField={SecretField}
            onClose={() => setEditing(null)}
            onSave={(entry) => {
              const next = withSource(value, editing.kind, entry, editing.before)
              if (!next) return
              onChange(next)
              setEditing(null)
            }}
          />
        ) : null}
      </div>
    )
  }
}

function SourceRow({
  name,
  badge,
  description,
  status,
  told,
  offers,
  actions,
}: {
  name: string
  badge?: string
  description: string
  status: Status | null
  told?: string
  offers: readonly Offer[]
  actions?: React.ReactNode
}) {
  return (
    <div className="devices-ui-source">
      <div className="devices-ui-source-text">
        <div className="devices-ui-source-name">
          <span className="devices-ui-title">{name}</span>
          {badge ? <Badge className="devices-ui-kind">{badge}</Badge> : null}
        </div>
        <p className="devices-ui-hint">{description}</p>
        {status && status.tone !== 'pending' ? (
          <p role="status" className="devices-ui-source-problem" data-tone={status.tone}>
            {status.text}
            {status.retry ? (
              <Button variant="ghost" size="sm" onClick={status.retry}>
                Retry
              </Button>
            ) : null}
          </p>
        ) : told ? (
          <p role="status" className="devices-ui-hint">
            {told}
          </p>
        ) : null}
      </div>
      {status?.tone === 'pending' ? (
        <span role="status" className="devices-ui-source-pending">
          <StatusDot tone="warn" pulse aria-hidden /> {status.text}
        </span>
      ) : (
        <div className="devices-ui-offers">
          {offers.map((offer) => (
            <PlatformIcon key={offer.platform} source={name} {...offer} />
          ))}
        </div>
      )}
      {actions ? <div className="devices-ui-source-actions">{actions}</div> : null}
    </div>
  )
}

function PlatformIcon({ source, platform, missing }: Offer & { source: string }) {
  const label = platform === 'ios' ? 'iOS' : 'Android'
  const text = missing ? `${label} not available: ${missing}` : `${label} available`
  const Icon = platform === 'ios' ? AppleIcon : AndroidIcon
  return (
    <Tooltip>
      <TooltipTrigger
        className="devices-ui-offer"
        data-there={missing ? undefined : true}
        aria-label={`${source}: ${text}`}
      >
        <Icon width={14} height={14} />
      </TooltipTrigger>
      <TooltipContent>{text}</TooltipContent>
    </Tooltip>
  )
}
