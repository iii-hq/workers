/** A computer as a tower: in the ink while it is on, an edge while it is off, and the taller the more memory it has. */

import { type Accessor, Box, Show } from '@iii-dev/native-ui'
import { type Power, STEPS, tallOf } from '../model/computers'
import type { Rect } from '../model/png'
import { Boxes, Ink, type InkColor, letterOf } from './ink'

const SAYS: Record<Power, string> = {
  on: 'on',
  coming: 'starting',
  going: 'turning off',
  off: 'off',
  failed: 'didn’t start',
}
/** Its place, of how tall it is: as wide as the widest one, and with room over and under it. */
const [WIDE, ROOM] = [0.549, 1.22]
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
    const { w } = letterOf(h())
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
    <Box width={roomOf(scale())} height={Math.round(h() * ROOM)} contentAlign="center">
      <Show
        when={props.power !== 'on' && edge()}
        fallback={<Ink of="b" size={letterOf(h()).size} label={label()} testTag={props.testTag} />}
      >
        {(e: Accessor<{ color: InkColor; w: number; of: Rect[] }>) => (
          <Boxes testTag={props.testTag} label={label()} color={e().color} width={e().w} height={h()} of={e().of} />
        )}
      </Show>
    </Box>
  )
}
