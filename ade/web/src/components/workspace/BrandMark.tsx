import { useEffect } from 'react'
import { Wordmark } from '@/components/ui/Wordmark'
import { StageArt } from '@/components/workspace/StageArt'
import {
  type RunningVersions,
  releaseStage,
  stageArt,
  stageIcon,
  stageLabel,
  versionsLine,
} from '@/lib/release-stage'
import { cn } from '@/lib/utils'

const MARK = 'h-[1.2rem] w-auto'

/**
 * The mark in the top bar. A stable release shows it bare; any other build
 * shows it on that build's colours with its name, so two consoles side by side
 * can't be mistaken for each other. The tab's icon follows.
 */
export function BrandMark({
  versions,
  className,
  spread = false,
}: {
  versions: RunningVersions
  className?: string
  /** Colour the whole corner of the bar around the mark, not only the mark. */
  spread?: boolean
}) {
  const stage = releaseStage(versions)

  useEffect(() => {
    const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]')
    if (icon) icon.href = new URL(stageIcon(stage), document.baseURI).href
  }, [stage])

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
        spread ? 'mr-6 pl-1.5' : 'relative overflow-hidden rounded-md px-2',
        className,
      )}
    >
      <span
        aria-hidden
        className={cn(
          'pointer-events-none absolute inset-y-0 left-0',
          spread ? 'stage-spread -z-1 w-56' : 'right-0',
        )}
      >
        <StageArt art={stageArt(stage)} />
      </span>
      <span className="relative flex">
        <Wordmark
          appearance="live"
          className={cn(MARK, 'fill-(--stage-ink)')}
        />
      </span>
      <span className="relative text-xs font-medium">{stageLabel(stage)}</span>
    </span>
  )
}
