import { Column, Text, useKept } from '@iii-dev/native-ui'

const PRICES: Record<string, { usd: number }> = { desk: { usd: 45 }, wall: { usd: 60 } }

/** What was kept is of the right shape, and of a version that had other lamps. */
export default function Main() {
  const [lamp] = useKept('lamp', 'desk')
  return (
    <Column>
      <Text>price: {PRICES[lamp()].usd}</Text>
    </Column>
  )
}
