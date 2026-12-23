/** The week of every project, and each environment's part of it: a widget leads here. */

import { Column, createMemo, iii, ListRow, Scroll, Show, Spinner, StatusDot } from '@iii-dev/native-ui'
import { weekOf } from '../model/week'
import { called, why } from '../model/words'
import { useWorld } from '../store'
import { AllPage } from '../ui/gate'
import { Each, huesOf, room } from '../ui/parts'
import { Told, useWeek } from '../ui/week'

export function WeekPage() {
  const world = useWorld()
  const week = useWeek(world)
  const hue = createMemo(() => huesOf(world.projects()))
  const pad = () => (room() === 'phone' ? 16 : 28)
  /** No wider than on Home: as many bars as a page draws at once, and lines short enough to read. */
  const wide = () => Math.min(716, (iii.env.width || 390) - 2 * pad())
  return (
    <AllPage world={world} testTag="week" title="This week">
      <Show when={week.all().value} fallback={<Spinner padding={32} />}>
        <Scroll weight={1}>
          <Column gap={8} width={wide() + 2 * pad()} padding={[20, pad(), 32, pad()]}>
            <Told of={week} w={wide()} tall={120} big />
            <Each of={week.each()} id={(x) => x.env.id} first={8} step={4}>
              {(x) => {
                const said = createMemo(() => weekOf([x()]))
                return (
                  <ListRow
                    testTag={`week:${x().env.id}`}
                    title={called(x().env)}
                    subtitle={
                      x().kept?.value
                        ? `${said().title}. ${said().detail}`
                        : `Couldn’t read it: ${why(x().kept?.error)}`
                    }
                    leading={<StatusDot hue={hue()(x().env.projectId)} />}
                    onPress={() => void iii.nav.push('env', { id: x().env.id, tab: 'deploys' })}
                  />
                )
              }}
            </Each>
          </Column>
        </Scroll>
      </Show>
    </AllPage>
  )
}
