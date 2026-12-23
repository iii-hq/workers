import type { LucideIcon } from '@iii-workers/icons'
import { ArrowRight, Blocks, Bot, Rocket } from '@iii-workers/icons'
import { Button } from './controls'
import { StepLayout } from './parts'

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
      {/* One centred column: the heading centred over the points, which
 stay a left-aligned list so their icons line up. */}
      <div className="mx-auto flex w-full max-w-[56ch] flex-col items-center gap-8">
        <header className="flex flex-col items-center gap-2 text-center">
          <h2 className="text-balance text-xl font-semibold leading-7 tracking-[-0.01em] text-ink">
            Welcome to{' '}
            <abbr
              title="iii's Agentic Development Environment"
              className="no-underline"
            >
              iii's ADE
            </abbr>
          </h2>
          <p className="text-pretty text-sm leading-5 text-muted-foreground">
            iii makes software easy to compose, observe, discover, extend, and
            react to.
          </p>
        </header>

        <ul className="flex w-fit max-w-full flex-col gap-5">
          {POINTS.map(({ icon: Icon, title, line }) => (
            <li key={title} className="flex items-start gap-3">
              <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted text-ink">
                <Icon className="size-4" strokeWidth={1.75} aria-hidden />
              </span>
              <span className="flex min-w-0 flex-col gap-0.5">
                <span className="text-sm font-medium leading-5 text-ink">
                  {title}
                </span>
                <span className="text-pretty text-sm leading-5 text-muted-foreground">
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
