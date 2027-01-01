// After T3 Code's `WrappedPage.tsx`: see NOTICE.
import type { ReactNode } from 'react'
import { ENDING } from './story/looks'
import { III_MARK } from './story/scene'
import { cssVars } from './story/stage'

function Mark({ className }: { readonly className: string }) {
  return (
    <svg
      viewBox={`${III_MARK.x} ${III_MARK.y} ${III_MARK.w} ${III_MARK.h}`}
      preserveAspectRatio="xMinYMax meet"
      aria-hidden="true"
      className={`wr-logo ${className}`}
    >
      {III_MARK.paths.map(({ d }) => (
        <path key={d} d={d} />
      ))}
    </svg>
  )
}

/** The first slide: a sentence, the mark on its own reflection, and what to do next. */
export function StartPage({ title, actions }: { readonly title: ReactNode; readonly actions: ReactNode }) {
  return (
    <div
      className="wr-start"
      style={cssVars({
        '--hg-bg': ENDING.bg,
        '--hg-ink': ENDING.ink,
        '--hg-accent': ENDING.accent,
        '--hg-chrome': ENDING.ink,
      })}
    >
      <h1>{title}</h1>
      <div className="wr-ground">
        <Mark className="wr-mark" />
      </div>
      <div className="wr-water">
        <Mark className="wr-mirror" />
      </div>
      <div className="wr-actions">{actions}</div>
    </div>
  )
}
