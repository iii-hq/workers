import { ChevronRight, Ellipsis, FunctionSquare } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import {
  MentionGlyph,
  mentionColor,
  mentionIcon,
} from '@/components/chat/mentions/appearance'
import type { MentionItem, MentionProvider } from '@/lib/mentions/types'
import { cn } from '@/lib/utils'
import { PathGlyph } from './FileMentionNode'

/** What every row of the composer's menus is made of: a glyph, the words, an end. */
function Row({
  icon,
  title,
  detail,
  mono = false,
  stacked = false,
  end,
}: {
  icon: ReactNode
  title: string
  detail?: string
  /** An identifier: a function, a file. */
  mono?: boolean
  /** The detail under the title instead of after it. */
  stacked?: boolean
  end?: ReactNode
}) {
  return (
    <>
      <span
        aria-hidden
        className="flex w-4.5 shrink-0 justify-center text-ink-faint"
      >
        {icon}
      </span>
      <span
        className={cn(
          'flex min-w-0 flex-1',
          stacked ? 'flex-col' : 'items-baseline gap-2.5',
        )}
      >
        <span
          className={cn(
            'truncate',
            !stacked && 'max-w-[70%] shrink-0',
            mono && 'font-mono text-sm',
          )}
        >
          {title}
        </span>
        {detail ? (
          <span
            className={cn(
              'text-body text-ink-faint',
              stacked ? 'line-clamp-2' : 'min-w-0 flex-1 truncate',
            )}
          >
            {detail}
          </span>
        ) : null}
      </span>
      {end}
    </>
  )
}

/** A file or a function: its name, then the folder or the description. */
export function MentionRow({
  icon,
  name,
  detail,
}: {
  icon: ReactNode
  name: string
  detail?: string
}) {
  return <Row mono icon={icon} title={name} detail={detail} />
}

/** A `/` menu row: the slug, and under it what it does. */
export function SlashRow({ name, detail }: { name: string; detail?: string }) {
  return (
    <Row
      stacked
      icon={<span className="font-mono text-base">/</span>}
      title={name}
      detail={detail}
    />
  )
}

/** The mark every function surface uses. */
export function FunctionGlyph() {
  return <FunctionSquare className="size-4.5" />
}

/** File or folder outline, the same one the inserted pill shows. */
export function FileGlyph({ path }: { path: string }) {
  return <PathGlyph path={path} size={18} />
}

const drillsIn = (
  <ChevronRight aria-hidden className="size-4 shrink-0 text-ink-ghost" />
)

/** A worker's mention source: picking it scopes the menu to `@<name>:`. */
export function ProviderRow({ provider }: { provider: MentionProvider }) {
  return (
    <Row
      icon={
        <MentionGlyph
          icon={mentionIcon(provider.icon)}
          color={mentionColor(provider.color)}
          className="size-4.5"
        />
      }
      title={provider.label}
      detail={`@${provider.name}`}
      end={drillsIn}
    />
  )
}

/** One provider item: its name, and under it its handle and a line of state. */
export function EntityRow({
  provider,
  item,
}: {
  provider: MentionProvider
  item: MentionItem
}) {
  return (
    <Row
      stacked
      icon={
        <MentionGlyph
          icon={mentionIcon(item.icon, provider.icon)}
          color={mentionColor(item.color, provider.color)}
          className="size-4.5"
        />
      }
      title={item.label}
      detail={[item.hint, item.description].filter(Boolean).join(' · ')}
    />
  )
}

/** Drill into a provider, carrying the text typed so far. */
export function ProviderMoreRow({ provider }: { provider: MentionProvider }) {
  return (
    <Row
      icon={<Ellipsis className="size-4.5" />}
      title={`More ${provider.label.toLowerCase()}`}
      end={drillsIn}
    />
  )
}

/** The row that reveals the next page of a long list. */
export function MoreRow({ remaining }: { remaining: number }) {
  return (
    <Row
      icon={<Ellipsis className="size-4.5" />}
      title="Show more"
      end={
        <span className="shrink-0 text-body text-ink-faint tabular-nums">
          {remaining} left
        </span>
      }
    />
  )
}
