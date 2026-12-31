import type { CSSProperties, ReactNode } from 'react'

/**
 * One of the three: a square head over its body, with eyes that follow the pointer (Eyes) and shut when it is
 * asleep. `u` is how wide it is and `stem` how tall its body, in px or any CSS length (a class of the caller's may set
 * `--u` and `--stem` instead). Decoration: a screen reader skips it, and so does PostHog's session replay
 * (`ph-no-capture`), which would write down each turn of its eyes.
 */
export function Figure({
  u,
  stem,
  asleep,
  hollow,
  tie,
  className,
  style,
  delay,
  children,
}: {
  u?: number | string
  stem?: number | string
  asleep?: boolean
  hollow?: boolean
  tie?: boolean
  className?: string
  style?: CSSProperties
  /** When it blinks, s: two side by side don't blink as one. */
  delay?: number
  children?: ReactNode
}) {
  const px = (v: number | string) => (typeof v === 'number' ? `${v}px` : v)
  const vars = {
    ...(u === undefined ? {} : { '--u': px(u) }),
    ...(stem === undefined ? {} : { '--stem': px(stem) }),
    ...(delay ? { '--blink': `${delay}s` } : {}),
    ...style,
  } as CSSProperties
  return (
    <span
      className={className ? `fig ph-no-capture ${className}` : 'fig ph-no-capture'}
      data-asleep={asleep || undefined}
      data-hollow={hollow || undefined}
      style={vars}
      aria-hidden
    >
      <span className="fig-head" />
      <span className="fig-body">
        {tie ? (
          <svg className="fig-tie" viewBox="0 0 20 100" preserveAspectRatio="none" aria-hidden="true">
            <path d="M0 0h20l-3.4 16H3.4zM3.6 20h12.8L20 86l-10 14L0 86z" />
          </svg>
        ) : null}
        {children}
      </span>
    </span>
  )
}

/** The iii mark, alive: three figures that stand as its letters. */
export function LivingMark({ className }: { className?: string }) {
  return (
    <span className={className ? `mark-alive ${className}` : 'mark-alive'} aria-hidden>
      <Figure u="var(--mu)" stem="calc(var(--mu) * 2.5)" />
      <Figure u="var(--mu)" stem="calc(var(--mu) * 2.5)" delay={0.6} />
      <Figure u="var(--mu)" stem="calc(var(--mu) * 2.5)" delay={1.7} />
    </span>
  )
}
