import type { LucideIcon } from '@iii-workers/icons'
import { ArrowRight, Blocks, Bot, Rocket } from '@iii-workers/icons'
import { Wordmark } from '@/components/ui/Wordmark'
import { cn } from '@/lib/utils'
import { Button } from './controls'
import { StepHeader, StepLayout } from './parts'

/** What a first-time visitor should take away, one short line each. */
const POINTS: readonly { icon: LucideIcon; title: string; line: string }[] = [
  {
    icon: Blocks,
    title: 'Everything is a Function',
    line: 'No line between a plugin, an extension, a service, or an API.',
  },
  {
    icon: Bot,
    title: 'Your agent fits right in',
    line: 'It works in your projects as naturally as their own code.',
  },
  {
    icon: Rocket,
    title: 'Ready in a minute',
    line: 'Connect your AI provider next, then start a project or an example.',
  },
]

export function WelcomeStep({
  onStart,
  onSkip,
}: {
  onStart: () => void
  onSkip: () => void
}) {
  return (
    <StepLayout
      centered
      footer={
        <>
          <Button variant="ghost" onClick={onSkip}>
            Skip setup
          </Button>
          <Button onClick={onStart}>
            Get started <ArrowRight aria-hidden />
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-5">
        <span aria-hidden className="flex @lg:hidden">
          <Wordmark className="mx-0 h-11" />
        </span>
        <Hero />
        <StepHeader
          title="Welcome to iii's ADE"
          lead="iii makes software easy to compose, observe, discover, extend, and react to."
        />
        <ul className="flex flex-col gap-5 @lg:gap-4">
          {POINTS.map(({ icon: Icon, title, line }) => (
            <li key={title} className="flex min-w-0 items-start gap-3.5">
              <Icon
                className="mt-0.5 size-5 shrink-0 text-ink-faint"
                aria-hidden
              />
              <span className="flex min-w-0 flex-col gap-0.5">
                <span className="text-base font-semibold leading-5.5 text-ink @lg:text-sm @lg:leading-5">
                  {title}
                </span>
                <span className="text-pretty text-base leading-5.5 text-muted-foreground @lg:text-sm @lg:leading-5">
                  {line}
                </span>
              </span>
            </li>
          ))}
        </ul>
      </div>
    </StepLayout>
  )
}

/** Real functions from a fresh engine, either side of the mark: the
 *  picture says "everything is a function" before the copy does. */
const LEFT = ['compose::list', 'harness::ask'] as const
const RIGHT = ['voice::doctor', 'ade::ui-manifest'] as const

/** One function, drawn like a call in Traces: a green dot for "ran". */
function Chip({ id, outer = false }: { id: string; outer?: boolean }) {
  return (
    <span
      className={cn(
        'shrink-0',
        // The outer pair only shows where all four fit.
        outer ? 'hidden @2xl:flex' : 'flex',
      )}
    >
      <span className="flex items-center gap-1.5 rounded-md border border-border bg-background py-1 pr-2 pl-1.5 font-mono text-xs leading-4 text-muted-foreground shadow-2xs">
        <span className="size-1.5 rounded-full bg-ok" />
        {id}
      </span>
    </span>
  )
}

function Hero() {
  return (
    <div
      aria-hidden
      className="relative hidden h-36 shrink-0 overflow-hidden rounded-xl border border-border bg-muted bg-[radial-gradient(var(--border)_1px,transparent_1px)] [background-size:16px_16px] @lg:block"
    >
      {/* Line and chips fade out together at the panel's edges, so nothing
          is cut mid-word and the wire never outruns the fade. */}
      <div className="absolute inset-0 flex items-center justify-center [mask-image:linear-gradient(to_right,transparent,black_6%,black_94%,transparent)]">
        <span className="absolute inset-x-0 top-1/2 h-px bg-border" />
        <div className="relative flex items-center gap-3">
          {LEFT.map((id, i) => (
            <Chip key={id} id={id} outer={i === 0} />
          ))}
          <span className="flex size-14 shrink-0 items-center justify-center rounded-xl border border-border bg-background text-ink shadow-raised">
            <Wordmark className="size-6" />
          </span>
          {RIGHT.map((id, i) => (
            <Chip key={id} id={id} outer={i === RIGHT.length - 1} />
          ))}
        </div>
      </div>
    </div>
  )
}
