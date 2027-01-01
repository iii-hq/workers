import type { ReactNode } from 'react'

/** A section of a page to look at: a title in the pixel type, a line under it, and the thing itself. */
export function Section({
  id,
  title,
  lead,
  aside,
  className,
  level = 2,
  children,
}: {
  id: string
  title: ReactNode
  lead?: ReactNode
  /** At the end of the title's line. */
  aside?: ReactNode
  className?: string
  level?: 1 | 2
  children: ReactNode
}) {
  const H = level === 1 ? 'h1' : 'h2'
  return (
    <section className={className ? `sec ${className}` : 'sec'} id={id} aria-labelledby={`${id}-title`}>
      <header className="sec-head">
        <div>
          <H className="pixel sec-title" id={`${id}-title`}>
            {title}
          </H>
          {lead ? <p className="sec-lead">{lead}</p> : null}
        </div>
        {aside}
      </header>
      {children}
    </section>
  )
}
