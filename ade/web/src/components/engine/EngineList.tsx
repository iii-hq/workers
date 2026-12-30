import {
  Check,
  Cloud,
  Eye,
  EyeOff,
  Monitor,
  Plus,
  Server,
  Trash2,
} from '@iii-workers/icons'
import {
  useEffect,
  useId,
  useMemo,
  useState,
  useSyncExternalStore,
} from 'react'
import { Switch } from '@/components/shadcn/switch'
import { IconButton } from '@/components/ui/IconButton'
import { navRowVariants } from '@/components/ui/nav-row'
import { Pressable } from '@/components/ui/Pressable'
import {
  EngineText,
  isRemoteAddress,
  saysAddress,
} from '@/components/workspace/EngineAddress'
import {
  findGoneComputers,
  markComputerGone,
  useGoneEngines,
} from '@/lib/cloud-gone'
import {
  ENGINE_KIND_LABEL,
  type EngineChoice,
  type EngineKind,
  engineChoices,
  loadSavedEngines,
  subscribeEngines,
} from '@/lib/engines'
import { cn } from '@/lib/utils'

/** One glyph per kind: this machine, an iii cloud engine, any other host. */
export function EngineGlyph({
  kind,
  className,
}: {
  kind: EngineKind
  className?: string
}) {
  const Icon = kind === 'local' ? Monitor : kind === 'cloud' ? Cloud : Server
  return <Icon aria-hidden className={cn('size-4 shrink-0', className)} />
}

/** The saved list, live across this tab and the others. */
export function useEngineChoices(homeAddress?: string): EngineChoice[] {
  // The serialized list is the snapshot: a stable string while nothing changes.
  const raw = useSyncExternalStore(
    subscribeEngines,
    () => JSON.stringify(loadSavedEngines()),
    () => '[]',
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: raw is the saved list's identity
  return useMemo(() => engineChoices(homeAddress), [raw, homeAddress])
}

/**
 * The saved iii Cloud engines whose computer was deleted there, checked
 * against iii Cloud each time the list shows.
 */
function useGoneCloudEngines(choices: EngineChoice[]): ReadonlySet<string> {
  const gone = useGoneEngines()
  const cloudKey = choices
    .filter((c) => c.saved?.cloud)
    .map((c) => c.id)
    .join(' ')
  // biome-ignore lint/correctness/useExhaustiveDependencies: cloudKey is the cloud engines' identity
  useEffect(() => {
    if (!cloudKey) return
    let live = true
    const saved = choices.flatMap((c) => (c.saved?.cloud ? [c.saved] : []))
    void findGoneComputers(saved).then((ids) => {
      if (live) for (const id of ids) markComputerGone(id)
    })
    return () => {
      live = false
    }
  }, [cloudKey])
  return gone
}

interface EngineListProps {
  choices: EngineChoice[]
  /** The engine this tab is on. */
  currentId: string
  onSwitch: (choice: EngineChoice) => void
  onRemove: (choice: EngineChoice) => void
  /** Its "Trust this engine" switch was pressed: ask first, nothing is saved here. */
  onTrust: (choice: EngineChoice) => void
  onAdd: () => void
  /** Rows a finger reaches: 44px instead of 40. */
  touch?: boolean
}

/**
 * Every engine this ADE knows, the current one ticked. A row switches to
 * its engine; a saved engine's trash button forgets it, and the switch
 * under it lets that engine's worker pages load here. The home engine (the
 * ADE worker's own) has neither: it is always there.
 */
export function EngineList({
  choices,
  currentId,
  onSwitch,
  onRemove,
  onTrust,
  onAdd,
  touch,
}: EngineListProps) {
  const ids = useId()
  const gone = useGoneCloudEngines(choices)
  const [shown, setShown] = useState(false)
  return (
    <div className="flex flex-col gap-0.5 font-inter font-normal">
      <ul aria-label="Engines" className="flex flex-col gap-0.5">
        {choices.map((choice) => {
          const current = choice.id === currentId
          return (
            <li key={choice.id} className="group/engine relative">
              <Pressable
                data-active={current || undefined}
                aria-current={current ? 'true' : undefined}
                data-engine-row={choice.id}
                onClick={() => {
                  if (!current) onSwitch(choice)
                }}
                className={cn(
                  navRowVariants({ size: 'auto' }),
                  'gap-2.5 py-2 text-ink',
                  touch ? 'min-h-11' : 'min-h-10',
                  !choice.home && 'pr-10',
                )}
              >
                <EngineGlyph
                  kind={choice.kind}
                  className={current ? 'text-ink' : 'text-ink-faint'}
                />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-sm">
                    <EngineText
                      text={choice.name}
                      address={choice.home ? null : choice.address}
                      shown={shown}
                    />
                  </span>
                  <span className="truncate text-xs text-ink-faint tabular-nums">
                    {gone.has(choice.id) ? (
                      <span className="text-destructive-ink">
                        Deleted in iii Cloud
                      </span>
                    ) : (
                      ENGINE_KIND_LABEL[choice.kind]
                    )}{' '}
                    ·{' '}
                    <EngineText
                      text={choice.address}
                      address={choice.address}
                      shown={shown}
                    />
                  </span>
                </span>
                {current ? (
                  <Check aria-label="Current engine" className="size-4" />
                ) : null}
              </Pressable>
              {choice.home ? null : (
                // Shown on the row's hover or focus (always on touch).
                <span className="absolute top-3 right-1 opacity-0 transition-opacity group-focus-within/engine:opacity-100 group-hover/engine:opacity-100 pointer-coarse:opacity-100">
                  <IconButton
                    label={
                      saysAddress(choice.name, choice.address)
                        ? 'Remove this engine'
                        : `Remove ${choice.name}`
                    }
                    tooltip="Remove"
                    size="sm"
                    onClick={() => onRemove(choice)}
                  >
                    <Trash2 className="size-4" aria-hidden />
                  </IconButton>
                </span>
              )}
              {choice.saved ? (
                <div
                  className={cn(
                    'flex items-center justify-between gap-2.5 pr-2 pl-8.5',
                    touch ? 'min-h-11' : 'min-h-9',
                  )}
                >
                  <label
                    htmlFor={`${ids}-${choice.id}`}
                    className="text-xs text-ink-faint"
                  >
                    Trust this engine
                  </label>
                  <Switch
                    id={`${ids}-${choice.id}`}
                    aria-label={`Trust this engine: ${choice.name}`}
                    checked={choice.saved.trusted === true}
                    onCheckedChange={() => onTrust(choice)}
                  />
                </div>
              ) : null}
            </li>
          )
        })}
      </ul>
      {choices.some((choice) => isRemoteAddress(choice.address)) ? (
        // A row is a button, so a finger can't show the address in it.
        <Pressable
          onClick={() => setShown((was) => !was)}
          className={cn(
            navRowVariants({ size: 'auto' }),
            'mt-1 gap-2.5',
            touch ? 'min-h-11' : 'min-h-9',
          )}
        >
          {shown ? (
            <EyeOff className="size-4" aria-hidden />
          ) : (
            <Eye className="size-4" aria-hidden />
          )}
          {shown ? 'Hide addresses' : 'Show addresses'}
        </Pressable>
      ) : null}
      <Pressable
        data-engine-add
        onClick={onAdd}
        className={cn(
          navRowVariants({ size: 'auto' }),
          'mt-1 gap-2.5',
          touch ? 'min-h-11' : 'min-h-9',
        )}
      >
        <Plus className="size-4" aria-hidden />
        Add engine
      </Pressable>
    </div>
  )
}
