import { Button, Column, createEffect, createSignal, iii, Text, useCall, useObserve } from '@iii-dev/native-ui'

interface Move {
  moved: number
  total: number
}

export default function Main() {
  const [move, { mutate }] = useCall<Move>('photos::progress')
  useObserve<Move>('photos::on-progress', () => ({ args: { album: 'summer' } }), mutate)
  const [alone, setAlone] = createSignal('')
  const [said, setSaid] = createSignal('nothing yet')
  const ask = (fn: string, payload: { album: string }, tell: (text: string) => void) =>
    iii.call<{ album: string }>(fn, payload).then(
      (done) => tell(`done with ${done.album}`),
      (error) => tell(error.code),
    )
  // Nobody touched anything.
  createEffect(() => {
    ask('photos::pause', { album: 'alone' }, setAlone)
  })
  return (
    <Column gap={8}>
      <Text>
        {move()?.moved ?? '…'} of {move()?.total ?? '…'}
      </Text>
      <Text>by itself: {alone()}</Text>
      <Text>touched: {said()}</Text>
      <Button text="Pause" onPress={() => ask('photos::pause', { album: 'summer' }, setSaid)} />
      <Button text="Delete" onPress={() => ask('photos::delete', { album: 'spring' }, setSaid)} />
    </Column>
  )
}
