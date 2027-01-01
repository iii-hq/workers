import type { CSSProperties } from 'react'

/** A small figure, a head on a body: somebody who chose, a check that passed. It says nothing that words do not. */
export function Figure({ tall, hollow, late }: { tall: number; hollow?: boolean; late?: number }) {
  const style = { '--tc-tall': `${tall}px`, ...(late === undefined ? {} : { '--tc-late': late }) } as CSSProperties
  return (
    <span aria-hidden className="tc-figure" data-hollow={hollow ? '' : undefined} style={style}>
      <b />
      <i />
    </span>
  )
}

const TALL = [20, 12, 26, 16, 22]

/** How tall somebody is among others, always the same for the same name. */
export const tallOf = (name: string, at: number): number => TALL[(name.length + at) % TALL.length]
