/** A computer as a tower: in the ink while it is on, an edge while it is off, and the taller the more memory it has. */

import { type Accessor, Box, Show, Text } from '@iii-dev/native-ui'
import { type Power, STEPS, tallOf } from '../model/computers'
import type { Rect } from '../model/png'
import { Boxes, type InkColor } from './ink'

const SAYS: Record<Power, string> = {
  on: 'on',
  coming: 'starting',
  going: 'turning off',
  off: 'off',
  failed: 'didn’t start',
}
/** Of the block of the code face, by how tall it is drawn: its width, the size of the letter, and its line (ui/bricks.tsx). */
const [WIDE, LETTER, LINE] = [0.549, 0.915, 1.22]
export const roomOf = (scale: number): number => Math.round(tallOf(32) * scale * WIDE)

export function Tower(props: {
  memory: number
  power: Power
  /** How far it has come, of the four steps. */
  step?: number | null
  /** 1 on its own card, less where a few stand side by side. */
  scale?: number
  label?: string
  testTag?: string
}) {
  const scale = () => props.scale ?? 1
  const h = () => Math.round(tallOf(props.memory) * scale())
  const edge = (): { color: InkColor; w: number; of: Rect[] } => {
    const w = Math.round(h() * WIDE)
    const done = props.power === 'coming' ? ((props.step ?? 0) + 0.5) / STEPS.length : 0
    const full = Math.round(h() * done)
    return {
      color: props.power === 'failed' ? 'red' : 'grey',
      w,
      of: [{ x: 0, y: 0, w, h: h(), edge: 1.5 }, ...(full ? [{ x: 0, y: h() - full, w, h: full }] : [])],
    }
  }
  const label = () => props.label ?? SAYS[props.power]
  return (
    <Box width={roomOf(scale())} height={Math.round(h() * LINE)} contentAlign="center">
      <Show
        when={props.power !== 'on' && edge()}
        fallback={
          // Only a letter has the ink of the theme and square corners.
          <Text
            testTag={props.testTag}
            a11yLabel={label()}
            role="codeSmall"
            size={h() * LETTER}
            maxLines={1}
            overflow="clip"
          >
            █
          </Text>
        }
      >
        {(e: Accessor<{ color: InkColor; w: number; of: Rect[] }>) => (
          <Boxes testTag={props.testTag} label={label()} color={e().color} width={e().w} height={h()} of={e().of} />
        )}
      </Show>
    </Box>
  )
}
