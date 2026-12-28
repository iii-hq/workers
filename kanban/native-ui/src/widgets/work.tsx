/** The tickets done, day by day, and who works now. */

import { Blocks, Column, defineWidget, List, Row, Show, Spinner, Text } from '@iii-dev/native-ui'
import { openTicket } from '../actions'
import type { Overview } from '../overview'
import { Heat } from '../pages/pulse'
import { nameOfPerson } from '../pieces'
import { hueOfProject, whenOf } from '../progress'
import { planBlocks, planWords } from '../rows'
import { Ago } from '../ui'
import { ABOUT, at, Frame, listOf, Say, SPARE, useHome } from './frame'

const WEEKS = 16
/** A day is 10 dp wide at least and 14 here, 4 apart; the grid leaves out the first weeks that don't fit. */
const DAY = 14
/** On a phone of 360 dp the 16 weeks fit to the last dp, with the one to spare. */
const GAP = 11

export const done = defineWidget({
  title: 'Tickets done',
  icon: 'activity',
  blurb: 'How many tickets were done this week, and each day of the last 16 weeks.',
  sizes: ['M'],
  params: ABOUT,
  view: () => {
    const home = useHome()
    const more = (o: Overview) => o.this_week - o.last_week
    /** The words give way until every week fits. */
    const words = () => Math.max(64, Math.min(84, home.w() - SPARE - GAP - WEEKS * DAY))
    const grid = () => home.w() - SPARE - GAP - words()
    const weeks = () => Math.min(WEEKS, Math.floor((grid() + 4) / DAY))
    return (
      <Frame
        tag="done"
        // What the answer for every project says of the days is of all of them.
        seen={{ ...home.seen, answer: () => (home.seen.answer()?.partial ? undefined : home.seen.answer()) }}
        subtitle={home.project()?.name}
        badge={home.project() && home.w() < 360 ? undefined : `${weeks()} weeks`}
        to={at(home.id())}
      >
        {(o) => (
          <Row gap={GAP} align="stretch" weight={1}>
            <Column gap={0} width={words()}>
              <Text testTag="this-week" role="display" size={o().this_week < 1000 ? 36 : 26} maxLines={1}>
                {String(o().this_week)}
              </Text>
              <Text role="small" tone="muted">
                this week,
              </Text>
              <Text testTag="than-last" role="small" tone="muted" maxLines={1}>
                {more(o()) ? `${Math.abs(more(o()))} ${more(o()) > 0 ? 'more' : 'less'}` : 'as before'}
              </Text>
            </Column>
            <Heat
              byDay={o().by_day}
              today={whenOf(o()).today}
              cell={Math.max(10, Math.min(14, Math.floor((grid() + 4) / WEEKS) - 4))}
            />
          </Row>
        )}
      </Frame>
    )
  },
})

function WorkingView() {
  const home = useHome()
  const all = () => home.seen.answer()?.working ?? []
  const count = () => all().length + (home.seen.answer()?.left_out.working ?? 0)
  const roomy = () => home.size() === 'L'
  /** Whether its steps have room beside the ticket's name: else they go under it. */
  const wide = () => home.w() >= 360
  /** Two rows and the line for the rest in two cells, five in four: as the room goes. */
  const pad = () => {
    const rows = Math.min(all().length || 1, roomy() ? 5 : 2)
    const line = all().length > rows ? 20 : 0
    return Math.max(0, Math.min(8, Math.floor((home.h() - SPARE - line) / rows / 2) - (roomy() && !wide() ? 21 : 17)))
  }
  const rows = listOf(() =>
    all().map((w) => ({
      key: `${w.session_id}:${w.ticket.key}`,
      ticket: w.ticket.key,
      doing: w.doing || `${nameOfPerson(w.who)} is on it`,
      title: w.ticket.title,
      plan: w.plan ? planBlocks(w.plan) : [],
      planWords: w.plan ? planWords(w.plan) : '',
      hue: hueOfProject(home.seen.answer()?.projects.find((p) => p.id === w.project_id)),
      beside: !!w.plan && roomy() && wide(),
      under: !!w.plan && roomy() && !wide(),
      since: w.since ?? 0,
      timed: !!w.since,
    })),
  )
  return (
    <Frame
      tag="working"
      seen={home.seen}
      subtitle={home.project()?.name}
      badge={count() ? String(count()) : undefined}
      to={at(home.id())}
    >
      {() => (
        <Show when={all().length} fallback={<Say tag="nobody-works" words="Nobody is at work now" icon="bot" />}>
          <List
            testTag="workers"
            weight={1}
            fit
            source={rows}
            templates={[
              (r) => (
                <Row gap={11} padding={[pad(), 0]}>
                  <Spinner size={14} />
                  <Column gap={1} weight={1}>
                    <Text
                      role="small"
                      tone="default"
                      maxLines={1}
                      text={r.doing}
                      onPress={(row: { ticket: string }) => void openTicket(row.ticket)}
                    />
                    <Text role="small" tone="muted" maxLines={1} text={r.title} />
                    <Column padding={[3, 0, 0, 0]} visible={r.under}>
                      <Blocks height={5} hue={r.hue as never} items={r.plan as never} label={r.planWords} />
                    </Column>
                  </Column>
                  <Blocks
                    width={96}
                    height={8}
                    hue={r.hue as never}
                    items={r.plan as never}
                    label={r.planWords}
                    visible={r.beside}
                  />
                  <Ago at={r.since as never} visible={r.timed as never} />
                </Row>
              ),
            ]}
          />
        </Show>
      )}
    </Frame>
  )
}

export const working = defineWidget({
  title: 'Working now',
  icon: 'bot',
  blurb: 'The agents at work: what each one is doing now, on which ticket, and since when.',
  sizes: ['M', 'L'],
  size: 'M',
  params: ABOUT,
  view: WorkingView,
})
