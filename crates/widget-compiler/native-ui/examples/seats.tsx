import { Column, createMemo, createSignal, Row, Segmented, Slider, Text } from '@iii-dev/native-ui'

// What a seat costs a month, paid by the month and by the year.
const MONTHLY = 12
const YEARLY = 10

// 1240 as 1,240: the app's script engine groups no digits.
const grouped = (n: number) => String(n).replace(/\B(?=(\d{3})+$)/g, ',')

export default function Main() {
  const [seats, setSeats] = createSignal(20)
  const [yearly, setYearly] = createSignal(true)
  const year = createMemo(() => seats() * 12 * (yearly() ? YEARLY : MONTHLY))
  const saved = createMemo(() => seats() * 12 * (MONTHLY - YEARLY))

  return (
    <Column gap={16}>
      <Row gap={12} align="end">
        <Column weight={1} gap={2}>
          <Text role="display">${grouped(year())}</Text>
          <Text tone="muted">a year for {seats()} people</Text>
        </Column>
        <Text tone={yearly() ? 'success' : 'muted'}>
          {yearly() ? 'saves' : 'by the year saves'} ${grouped(saved())}
        </Text>
      </Row>
      <Slider min={1} max={100} step={1} value={seats()} label={`${seats()} seats`} onChange={setSeats} />
      <Segmented
        options={['By the month', 'By the year']}
        selected={yearly() ? 1 : 0}
        onSelect={(at) => setYearly(at === 1)}
      />
    </Column>
  )
}
