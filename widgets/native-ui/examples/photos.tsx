import type { IiiError } from '@iii-dev/native-ui'
import { Button, Column, createSignal, iii, Progress, Row, Show, Text, useCall, useObserve } from '@iii-dev/native-ui'

interface Move {
  moved: number
  total: number
  paused: boolean
}

// 1240 as 1,240: the app's script engine groups no digits.
const grouped = (n: number) => String(n).replace(/\B(?=(\d{3})+$)/g, ',')

export default function Main() {
  const [move, { mutate }] = useCall<Move>('photos::progress')
  // From here on, each event is the whole of it, as the function above answers.
  useObserve<Move>('photos::on-progress', () => ({}), mutate)

  const [busy, setBusy] = createSignal(false)
  const turn = async (paused: boolean) => {
    setBusy(true)
    try {
      mutate(paused ? await iii.call<Move>('photos::resume') : await iii.call<Move>('photos::pause'))
    } catch (error) {
      const { code, message } = error as IiiError
      // `said_no`: the person did, just now.
      if (code !== 'said_no') iii.ui.toast(message, 'error')
    }
    setBusy(false)
  }

  return (
    <Show when={move()} fallback={<Text tone="muted">{move.error ? 'The move doesn’t answer.' : 'Counting…'}</Text>}>
      {(now) => (
        <Column gap={12}>
          <Column gap={2}>
            <Text role="display">{grouped(now().moved)}</Text>
            <Text tone="muted">of {grouped(now().total)} photos are in Storage</Text>
          </Column>
          <Progress value={now().moved / now().total} tone={now().paused ? 'muted' : 'success'} />
          <Row gap={12} align="center">
            <Button text={now().paused ? 'Go on' : 'Pause'} loading={busy()} onPress={() => turn(now().paused)} />
            <Show when={now().paused}>
              <Text tone="muted">Nothing moves until you go on</Text>
            </Show>
          </Row>
        </Column>
      )}
    </Show>
  )
}
