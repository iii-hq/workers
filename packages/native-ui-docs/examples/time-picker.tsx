/**
 * TimePicker is the platform's own picker, open in the page. Its value is a
 * wall-clock string with no zone (`HH:mm`, `YYYY-MM-DD`, `YYYY-MM-DDTHH:mm`):
 * the worker turns it into an instant, in the zone it knows.
 */
import { Column, createSignal, defineApp, Page, Scroll, Text, TimePicker } from '@iii-dev/native-ui'

function Root() {
  const [time, setTime] = createSignal('09:00')
  const [date, setDate] = createSignal('2026-12-24')
  const [moment, setMoment] = createSignal<string | null>(null)
  return (
    <Page title="TimePicker">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <Text role="micro" tone="muted">{`Time, every 5 minutes: ${time()}`}</Text>
          <TimePicker value={time()} step={5} onChange={setTime} />
          <Text role="micro" tone="muted">{`Date, within a range: ${date()}`}</Text>
          <TimePicker kind="date" value={date()} min="2026-12-18" max="2027-01-31" onChange={setDate} />
          <Text role="micro" tone="muted">{`Date and time, nothing chosen yet: ${moment() ?? 'none'}`}</Text>
          <TimePicker kind="datetime" value={moment()} onChange={setMoment} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
