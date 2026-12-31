import {
  Blocks,
  ChevronDown,
  ChevronRight,
  Folder,
  GitPullRequest,
  GitPullRequestDraft,
  type IconComponent,
  Lock,
  Package,
  Plus,
  UserRound,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import {
  MentionGlyph,
  mentionColor,
  mentionIcon,
} from '@/components/chat/mentions/appearance'
import { Kbd } from '@/components/ui/Kbd'
import type { MentionItem, MentionProvider } from '@/lib/mentions/types'
import type { PullRequestHit } from '@/lib/pull-request-search'
import type { SkillOrigin } from '@/lib/slash-commands'
import { cn } from '@/lib/utils'
import { PathGlyph } from './FileMentionNode'

/**
 * One-line rows for the composer's typeahead menus. The name carries the
 * weight (small, semibold), the detail — a function's description, a
 * file's folder — trails it in faint ink and is the part that gives way
 * to the ellipsis first. The row is a flex line with `min-w-0` on both
 * spans so `truncate` actually has something to truncate against.
 */

interface MentionRowProps {
  icon: ReactNode
  name: string
  detail?: string
  /** Emphasise the name less (a folder row, say). */
  quiet?: boolean
}

export function MentionRow({ icon, name, detail, quiet }: MentionRowProps) {
  return (
    <>
      <span
        aria-hidden="true"
        className="flex w-4 shrink-0 items-center justify-center text-accent-ink"
      >
        {icon}
      </span>
      <span
        className={cn(
          'min-w-0 max-w-[70%] shrink truncate font-mono text-xs font-semibold text-ink',
          quiet && 'text-ink-faint',
        )}
      >
        {name}
      </span>
      {detail ? (
        <span className="min-w-0 flex-1 truncate font-mono text-meta text-ink-faint">
          {detail}
        </span>
      ) : null}
    </>
  )
}

const ORIGIN_ICON: Record<SkillOrigin['kind'], IconComponent> = {
  project: Folder,
  personal: UserRound,
  worker: Blocks,
  kit: Package,
}

/**
 * A `/` menu row: the slug in 14px ink, its description trailing in muted
 * ink and giving way to the ellipsis first, and where a skill comes from.
 */
export function SlashRow({
  sign = '/',
  name,
  detail,
  origin,
  hint = true,
}: {
  /** What was typed to open the menu. */
  sign?: string
  name: string
  detail?: string
  origin?: SkillOrigin
  /** The browser's own tooltip; off where a card shows the row in full. */
  hint?: boolean
}) {
  const OriginIcon = origin && ORIGIN_ICON[origin.kind]
  return (
    <>
      <span
        aria-hidden="true"
        className="flex w-3 shrink-0 justify-center font-mono text-sm text-muted-foreground"
      >
        {sign}
      </span>
      <span className="min-w-0 max-w-[45%] shrink-0 truncate font-inter text-sm font-medium text-foreground">
        {name}
      </span>
      {detail ? (
        <span
          title={hint ? detail : undefined}
          className="min-w-0 flex-1 truncate font-inter text-sm text-muted-foreground"
        >
          {detail}
        </span>
      ) : null}
      {origin && OriginIcon ? (
        <span
          data-skill-origin={origin.kind}
          className="ms-auto flex max-w-[30%] shrink-0 items-center gap-1 font-inter text-xs text-muted-foreground"
        >
          <OriginIcon aria-hidden="true" className="size-4 shrink-0" />
          <span className="truncate">{origin.label}</span>
        </span>
      ) : null}
    </>
  )
}

/** A secret kept for this chat, by its name, or the row that adds one. */
export function SecretRow({
  name,
  detail,
  add = false,
}: {
  name: string
  detail?: string
  add?: boolean
}) {
  const Icon = add ? Plus : Lock
  return (
    <>
      <Icon
        aria-hidden="true"
        className="size-4 shrink-0 text-muted-foreground"
      />
      <span className="min-w-0 max-w-[60%] shrink-0 truncate font-inter text-sm font-medium text-foreground">
        {name}
      </span>
      {detail ? (
        <span className="min-w-0 flex-1 truncate font-inter text-sm text-muted-foreground">
          {detail}
        </span>
      ) : null}
    </>
  )
}

/** The `ƒ` mark every function surface uses. */
export function FunctionGlyph() {
  return <span className="font-semibold italic leading-none text-body">ƒ</span>
}

/** File or folder outline, the same one the inserted pill shows. */
export function FileGlyph({ path }: { path: string }) {
  return <PathGlyph path={path} />
}

export function pullRequestState({ state, author }: PullRequestHit): string {
  return author ? `${state} · ${author}` : state
}

/** A pull request: number and title, then its state and who opened it. */
export function PullRequestMenuRow({ pull }: { pull: PullRequestHit }) {
  const Icon = pull.state === 'draft' ? GitPullRequestDraft : GitPullRequest
  return (
    <>
      <span
        aria-hidden="true"
        className="flex w-4 shrink-0 items-center justify-center text-ink-faint"
      >
        <Icon className="size-4" />
      </span>
      <span className="shrink-0 font-mono text-meta text-ink-faint">
        #{pull.number}
      </span>
      <span className="min-w-0 max-w-[60%] shrink truncate font-sans text-xs font-medium text-ink">
        {pull.title}
      </span>
      <span className="min-w-0 flex-1 truncate font-sans text-meta text-ink-faint">
        {pullRequestState(pull)}
      </span>
    </>
  )
}

/** A worker's mention source: picking it scopes the menu to `@<name>:`. */
export function ProviderRow({ provider }: { provider: MentionProvider }) {
  return (
    <>
      <span
        aria-hidden="true"
        className="flex w-4 shrink-0 items-center justify-center"
      >
        <MentionGlyph
          icon={mentionIcon(provider.icon)}
          color={mentionColor(provider.color)}
          className="size-4"
        />
      </span>
      <span className="min-w-0 shrink truncate font-mono text-xs font-semibold text-ink">
        @{provider.name}
      </span>
      <span className="min-w-0 flex-1 truncate font-sans text-meta text-ink-faint">
        {provider.label}
      </span>
      <Kbd className="shrink-0">tab</Kbd>
    </>
  )
}

/** One provider item: its icon, handle, name and a line of state. */
export function EntityRow({
  provider,
  item,
}: {
  provider: MentionProvider
  item: MentionItem
}) {
  return (
    <>
      <span
        aria-hidden="true"
        className="flex w-4 shrink-0 items-center justify-center"
      >
        <MentionGlyph
          icon={mentionIcon(item.icon, provider.icon)}
          color={mentionColor(item.color, provider.color)}
          className="size-4"
        />
      </span>
      {item.hint ? (
        <span className="shrink-0 font-mono text-meta text-ink-faint">
          {item.hint}
        </span>
      ) : null}
      <span className="min-w-0 max-w-[60%] shrink truncate font-sans text-xs font-medium text-ink">
        {item.label}
      </span>
      {item.description ? (
        <span className="min-w-0 flex-1 truncate font-sans text-meta text-ink-faint">
          {item.description}
        </span>
      ) : null}
    </>
  )
}

/** Drill into a provider, carrying the text typed so far. */
export function ProviderMoreRow({ provider }: { provider: MentionProvider }) {
  return (
    <>
      <span
        aria-hidden="true"
        className="flex w-4 shrink-0 items-center justify-center text-ink-faint"
      >
        <ChevronRight className="size-4" />
      </span>
      <span className="min-w-0 flex-1 truncate font-sans text-meta font-medium text-ink-faint">
        more {provider.label.toLowerCase()}
      </span>
      <Kbd className="shrink-0">tab</Kbd>
    </>
  )
}

/** The row that reveals the next page of a long list. */
export function MoreRow({ remaining }: { remaining: number }) {
  return (
    <>
      <span
        aria-hidden="true"
        className="flex w-4 shrink-0 items-center justify-center text-ink-faint"
      >
        <ChevronDown className="size-4" />
      </span>
      <span className="min-w-0 truncate font-mono text-meta font-semibold text-ink-faint">
        show more
      </span>
      <span className="min-w-0 flex-1 truncate font-mono text-meta text-ink-ghost tabular-nums">
        {remaining} left
      </span>
    </>
  )
}
