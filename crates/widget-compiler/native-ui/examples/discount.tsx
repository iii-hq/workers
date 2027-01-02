import { Column, createMemo, Segmented, Slider, Text, useKept } from '@iii-dev/native-ui'

const LAMPS = [
  { name: 'Desk', price: 45, cost: 27 },
  { name: 'Wall', price: 60, cost: 33 },
  { name: 'Floor', price: 120, cost: 66 },
]

const dollars = (n: number) => `${n < 0 ? '−' : ''}$${Math.abs(n).toFixed(2)}`

export default function Main() {
  // What the person sets is there again when they come back, and after a new version.
  const [off, setOff] = useKept('off', 15)
  // One that a later version takes away isn't chosen any more.
  const [name, setName] = useKept('lamp', 'Desk', (kept) => LAMPS.some((lamp) => lamp.name === kept))

  const lamp = () => LAMPS.find((one) => one.name === name()) ?? LAMPS[0]
  const sells = createMemo(() => lamp().price * (1 - off() / 100))
  const left = createMemo(() => sells() - lamp().cost)

  return (
    <Column gap={16}>
      <Column gap={2}>
        <Text role="display">{dollars(left())}</Text>
        {/* In words that the person can say in the conversation: you don't see what they set. */}
        <Text tone={left() < 0 ? 'danger' : 'muted'}>
          {left() < 0 ? 'lost' : 'left'} on a {lamp().name.toLowerCase()} lamp: {off()}% off, sells at{' '}
          {dollars(sells())}
        </Text>
      </Column>
      <Slider min={0} max={60} step={5} value={off()} label={`${off()}% off`} onChange={setOff} />
      <Segmented
        options={LAMPS.map((one) => one.name)}
        selected={LAMPS.indexOf(lamp())}
        onSelect={(at) => setName(LAMPS[at].name)}
      />
    </Column>
  )
}
