import { Button, Column, createEffect, createSignal, Show, Text, useKept } from '@iii-dev/native-ui'

const LAMPS = ['desk', 'wall']

const Off = () => {
  const [off, setOff] = useKept('off', 15)
  return (
    <>
      <Text>again: {off()}</Text>
      <Button text="More" onPress={() => setOff((before) => before + 10)} />
    </>
  )
}

export default function Main() {
  const [off, setOff] = useKept('off', 15)
  const [lamp] = useKept('lamp', 'desk', (kept) => LAMPS.includes(kept))
  const [throws] = useKept('throws', 'a', (kept) => JSON.parse(kept))
  const [list] = useKept('list', [{ name: 'a', on: true }])
  const [any] = useKept<string | null>('any', null)
  const [empty] = useKept<number[]>('empty', [])
  const [open, setOpen] = createSignal(true)
  const [told, tell] = createSignal(0)
  // What sets it doesn't wait for it.
  createEffect(() => told() && setOff((before) => before + 1))
  return (
    <Column>
      <Text>off: {off()}</Text>
      <Text>lamp: {lamp()}</Text>
      <Text>throws: {throws()}</Text>
      <Text>list: {JSON.stringify(list()).replace(/"/g, '')}</Text>
      <Text>any: {any() ?? 'none'}</Text>
      <Text>empty: {empty().length}</Text>
      <Show when={open()}>
        <Off />
      </Show>
      <Button text="25" onPress={() => setOff(25)} />
      <Button text="Tell" onPress={() => tell(told() + 1)} />
      <Button text="Close" onPress={() => setOpen(!open())} />
    </Column>
  )
}
