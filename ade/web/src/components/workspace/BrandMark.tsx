import { Wordmark } from '@/components/ui/Wordmark'
import { StageArt } from '@/components/workspace/StageArt'
import {
  type RunningVersions,
  releaseStage,
  stageArt,
  stageLabel,
  versionsLine,
} from '@/lib/release-stage'
import { cn } from '@/lib/utils'

const MARK = 'h-[1.2rem] w-auto'

/**
 * The mark in the top bar. A stable release shows it bare; any other build
 * shows it on that build's colours with its name, so two consoles side by side
 * can't be mistaken for each other.
 */
export function BrandMark({
  versions,
  className,
  spread = false,
}: {
  versions: RunningVersions
  className?: string
  /**
   * Colour the whole corner around the mark, not only the mark. For a bar 48px
   * high that is an `@container`.
   */
  spread?: boolean
}) {
  const stage = releaseStage(versions)

  if (!stage) {
    return (
      <span
        className={cn(
          'flex size-8 shrink-0 items-center justify-center',
          className,
        )}
      >
        <Wordmark appearance="live" className={MARK} />
      </span>
    )
  }

  return (
    <span
      data-stage={stage}
      title={versionsLine(versions) || undefined}
      className={cn(
        'flex h-8 shrink-0 items-center gap-2 text-(--stage-ink)',
        spread
          ? 'me-1.5 ps-1.5 @5xl:me-6'
          : 'relative overflow-hidden rounded-md px-2',
        className,
      )}
    >
      {/* 48px high on a phone too: smaller, its bright part is behind the word. */}
      <span
        aria-hidden
        className={cn(
          'pointer-events-none absolute start-0 top-0 h-12',
          spread ? 'stage-spread -z-1 w-20 @5xl:w-56' : 'end-0',
        )}
      >
        <StageArt art={stageArt(stage)} />
      </span>
      <span className="relative flex">
        <Wordmark appearance="live" tone="inverse" className={MARK} />
      </span>
      {/* In a narrow bar the tabs need the room: the colours stay. */}
      <span
        className={cn(
          'relative text-xs font-medium',
          spread && '@max-5xl:sr-only',
        )}
      >
        {stageLabel(stage)}
      </span>
    </span>
  )
}
