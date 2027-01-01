import { Button } from '@/components/shadcn/button'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import { Pressable } from '@/components/ui/Pressable'
import { useMentionProviders } from '@/lib/mentions/providers'
import type { MentionProvider, MentionView } from '@/lib/mentions/types'
import { useMentionView } from '@/lib/mentions/views'
import { ExtensionScopeProvider } from '@/lib/ui-scope'
import { useExtMentionRenderer } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import {
  MentionGlyph,
  mentionColor,
  mentionIcon,
  mentionToneClass,
} from './appearance'
import { useOpenMention } from './open-mention'

interface MentionPreviewCardProps {
  name: string
  id: string
}

const cardShell =
  'min-w-0 rounded-lg border border-edge bg-popover px-4 py-3 font-inter text-sm text-ink shadow-floating'

/**
 * The preview of one mention, shown when its pill is hovered: the worker's
 * own renderer when it registered one (`host.mentions.registerRenderer`),
 * the generic card otherwise — and the generic card again if that renderer
 * throws.
 */
export function MentionPreviewCard({ name, id }: MentionPreviewCardProps) {
  const state = useMentionView(name, id)
  const provider = useMentionProviders().byName.get(name)
  const renderer = useExtMentionRenderer(name)
  const open = useOpenMention()

  if (state.status === 'loading') {
    return (
      <div className={cn(cardShell, 'flex items-center gap-2')}>
        <span className="h-3 w-24 animate-pulse rounded-xs bg-surface" />
        <span className="h-3 w-40 animate-pulse rounded-xs bg-surface" />
      </div>
    )
  }
  if (state.status !== 'ready') {
    const message =
      state.status === 'missing'
        ? `${provider?.label ?? name}: this item no longer exists`
        : state.status === 'unknown-provider'
          ? `No installed worker provides @${name} mentions`
          : `Could not load @${name}: ${state.message}`
    return <div className={cn(cardShell, 'text-ink-faint')}>{message}</div>
  }

  const view = state.view
  const onOpen = () => {
    open(view.open)
  }
  const generic = (
    <GenericMentionCard
      provider={provider}
      name={name}
      view={view}
      onOpen={view.open ? onOpen : undefined}
    />
  )
  if (!renderer) return generic
  const Preview = renderer.Preview
  return (
    <ExtensionScopeProvider scope={renderer.scope}>
      <div data-iii-ui={renderer.scope} style={{ display: 'contents' }}>
        <ErrorBoundary fallback={() => generic}>
          <Preview provider={name} view={view} open={onOpen} />
        </ErrorBoundary>
      </div>
    </ExtensionScopeProvider>
  )
}

interface GenericMentionCardProps {
  provider?: MentionProvider
  name: string
  view: MentionView
  onOpen?: () => void
}

/** Fields the generic card shows at most. */
const CARD_FIELDS = 6

/** Icon, provider and handle on top; the name; a line of context; fields. */
export function GenericMentionCard({
  provider,
  name,
  view,
  onOpen,
}: GenericMentionCardProps) {
  const color = mentionColor(view.color, provider?.color)
  const icon = mentionIcon(view.icon, provider?.icon)
  const fields = (view.fields ?? []).slice(0, CARD_FIELDS)
  return (
    <div className={cardShell} data-mention-card={name}>
      <div className="flex h-control-sm min-w-0 items-center gap-2 text-body text-ink-faint">
        <MentionGlyph icon={icon} color={color} className="size-4 shrink-0" />
        <span className="min-w-0 flex-1 truncate">
          {[provider?.label ?? name, view.hint].filter(Boolean).join(' · ')}
        </span>
        {onOpen ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={onOpen}
            className="-mr-2.5"
          >
            Open
          </Button>
        ) : null}
      </div>
      {onOpen ? (
        <Pressable
          onClick={onOpen}
          className="mt-1 block max-w-full truncate text-left text-base leading-5 font-semibold text-ink hover:underline focus-visible:underline"
        >
          {view.label}
        </Pressable>
      ) : (
        <div className="mt-1 truncate text-base leading-5 font-semibold text-ink">
          {view.label}
        </div>
      )}
      {view.description ? (
        <div className="mt-1 line-clamp-2 text-sm text-ink-faint">
          {view.description}
        </div>
      ) : null}
      {fields.length > 0 ? (
        <dl className="mt-3 grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-2 border-t border-edge pt-3 text-body">
          {fields.map((field) => (
            <div key={field.label} className="contents">
              <dt className="text-ink-faint">{field.label}</dt>
              <dd className={cn('truncate', mentionToneClass(field.tone))}>
                {field.value}
              </dd>
            </div>
          ))}
        </dl>
      ) : null}
    </div>
  )
}
