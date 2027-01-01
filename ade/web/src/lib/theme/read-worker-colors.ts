import type { LookOffer } from '@/types/injectable-ui'
import { plainWords } from '../chat-parts'
import { readPartChoice } from '../part-entries'
import { plainFields } from '../parts/plain-fields'
import { CODE_TONE_NAMES } from './code'
import { plainColor } from './color'
import type { OfferedColors } from './colors'
import { ROLES } from './palette'
import type { ThemeSide } from './themes'

const CALL = 'looks.offer'

function readColors(
  value: unknown,
  names: readonly string[],
): Record<string, string> {
  const raw = plainFields(value, names, CALL)
  return Object.fromEntries(
    Object.entries(raw).map(([name, one]) => {
      const color = plainColor(one)
      if (color === null)
        throw new Error(
          `${CALL}: ${name} is no hex, rgb(), hsl() or oklch() color`,
        )
      return [name, color]
    }),
  )
}

function readSide(value: unknown, mode: string): ThemeSide {
  const { colors, code } = plainFields(value, ['colors', 'code'], CALL)
  const read = readColors(colors, ROLES)
  if (Object.keys(read).length === 0)
    throw new Error(`${CALL}: ${mode} needs at least one color`)
  return {
    colors: read,
    ...(code !== undefined && { code: readColors(code, CODE_TONE_NAMES) }),
  }
}

/**
 * The colors a worker offers, checked: known names and plain colors, nothing
 * else. They are drawn through the same guard as any theme, so text stays
 * readable. Throws at the call that got it wrong.
 */
export function readWorkerColors(
  offer: LookOffer<'colors'>,
  scope: string,
  path: string,
): Omit<OfferedColors, 'key' | 'title'> {
  const raw = plainFields(offer, ['id', 'title', 'description', 'look'], CALL)
  const id = `${scope}/${raw.id}`
  if (typeof raw.id !== 'string' || readPartChoice(id) === null)
    throw new Error(`${CALL}: a kebab-case id is required`)
  const name = typeof raw.title === 'string' ? plainWords(raw.title, 48) : ''
  if (name === '') throw new Error(`${CALL}: a title is required`)
  const { light, dark } = plainFields(raw.look, ['light', 'dark'], CALL)
  if (light === undefined && dark === undefined)
    throw new Error(`${CALL}: colors for light, for dark or for both`)
  const theme = {
    id,
    name,
    from: path,
    ...(light !== undefined && { light: readSide(light, 'light') }),
    ...(dark !== undefined && { dark: readSide(dark, 'dark') }),
  }
  return {
    description:
      typeof raw.description === 'string'
        ? plainWords(raw.description, 120)
        : undefined,
    path,
    // It has no code: what it says is all there is to it.
    revision: JSON.stringify([light, dark]),
    theme,
  }
}
