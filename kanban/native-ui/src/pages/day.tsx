/** A day, picked and never typed, or none. Leaves through `nav.pop({day})`: `YYYY-MM-DD`, or null for no day. */

import {
  Button,
  Column,
  createSignal,
  iii,
  type JsonObject,
  Page,
  Row,
  Text,
  TimePicker,
  usePage,
} from '@iii-dev/native-ui'
import { dateOf, dayOf, isoOf, WEEKDAYS, weekdayOf } from '../days'
import { when } from '../pulse'

/** The day it opens on, counted from today, when there is none yet. */
const SOON = 14

/** Asks for a day; undefined after Back. */
export async function pickDay(title: string, day: string | null): Promise<string | null | undefined> {
  const said = await iii.nav.push<{ day: string | null }>('day', { title, day })
  return said && 'day' in said ? (typeof said.day === 'string' ? said.day : null) : undefined
}

export function DayPage(props: { params: JsonObject }) {
  const page = usePage()
  const was = typeof props.params.day === 'string' ? props.params.day : null
  const [day, setDay] = createSignal(was ?? isoOf(when().today + SOON))
  const words = () => {
    const d = dayOf(day())
    return d === null ? '' : `${WEEKDAYS[weekdayOf(d)]}, ${dateOf(d, when().today)}`
  }
  return (
    <Page
      testTag="day-page"
      title={String(props.params.title ?? 'Due')}
      bottom={
        <Row gap={8} padding={[8, 12]}>
          <Button testTag="no-day" weight={1} visible={was !== null} onPress={() => page.pop({ day: null })}>
            No date
          </Button>
          <Button testTag="save-day" weight={1} kind="primary" onPress={() => page.pop({ day: day() })}>
            Set the day
          </Button>
        </Row>
      }
    >
      <Column gap={12} padding={[8, 12]} align="center">
        <Text testTag="day-words" role="strong">
          {words()}
        </Text>
        <TimePicker testTag="day" kind="date" value={day()} onChange={setDay} />
      </Column>
    </Page>
  )
}
