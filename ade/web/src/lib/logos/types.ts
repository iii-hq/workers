/** A colour for each theme. Never the text colour: a logo looks the same
 *  in a faint heading and in a selected row. */
export interface LogoFill {
  light: string
  dark: string
}

export const BLACK_WHITE: LogoFill = { light: '#000000', dark: '#ffffff' }

/** One colour in both themes. */
export const both = (color: string): LogoFill => ({ light: color, dark: color })

interface LogoGradient {
  x1: number
  y1: number
  x2: number
  y2: number
  stops: readonly { offset: number; color: string }[]
}

export interface LogoPath {
  d: string
  fillRule?: 'evenodd' | 'nonzero'
  /** This path's own colour, where it isn't the logo's. */
  fill?: LogoFill
  gradient?: LogoGradient
}

export type Logo =
  /** Drawn from its paths. */
  | { viewBox: string; fill: LogoFill; paths: readonly LogoPath[] }
  /** A one-colour SVG document, painted as a mask: no markup in it can run. */
  | { svg: string; fill: LogoFill }
  /** A picture in its own colours, as a data URL. */
  | { image: string }
