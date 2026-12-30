/** What each worker of an environment is told, version by version. */
import { Column, type JsonObject } from '@iii-dev/native-ui'
import { useWorld } from '../store'
import { ConfigView } from '../ui/config'
import { EnvFrame } from '../ui/envframe'
import { EnvTag, room } from '../ui/parts'

export function ConfigPage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const world = useWorld(() => [id])
  return (
    <EnvFrame testTag="config" world={world} id={id} tree={false} alone>
      {(e) => (
        <Column weight={1}>
          <Column padding={[10, 16, 0, 16]} align="start">
            <EnvTag env={e()} />
          </Column>
          <ConfigView world={world} env={e} halves={room() !== 'phone'} />
        </Column>
      )}
    </EnvFrame>
  )
}
