/**
 * The tour of the playground's written run: the next show counts down, the
 * road goes to the last one, and a city opens what it sold.
 */
import {
  Badge,
  Button,
  Card,
  Column,
  Countdown,
  createMemo,
  createSignal,
  defineApp,
  For,
  Icon,
  iii,
  Meter,
  Page,
  Road,
  Row,
  Scroll,
  Slider,
  Spine,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

const HOUR = 3_600_000
const DAY = 24 * HOUR
const now = Date.now()
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
const dateOf = (at: number) => `${MONTHS[new Date(at).getMonth()]} ${new Date(at).getDate()}`

interface Show {
  city: string
  hall: string
  at: number
  sold: number
  of: number
  /** From the show before it. */
  km: number
}
const SHOWS: Show[] = [
  { city: 'Porto', hall: 'Hard Club', at: now - 6 * DAY, sold: 420, of: 420, km: 0 },
  { city: 'Vigo', hall: 'La Fábrica', at: now - 4 * DAY, sold: 266, of: 300, km: 151 },
  { city: 'Bilbao', hall: 'Kafe Antzokia', at: now + 9 * HOUR + 23 * 60_000, sold: 512, of: 560, km: 603 },
  { city: 'Toulouse', hall: 'Le Bikini', at: now + 3 * DAY, sold: 700, of: 700, km: 451 },
  { city: 'Lyon', hall: 'Le Sucre', at: now + 5 * DAY, sold: 287, of: 650, km: 538 },
  { city: 'Turin', hall: 'Spazio 211', at: now + 8 * DAY, sold: 118, of: 400, km: 310 },
]
/** Litres in a kilometre, with four people, a drum kit and a cat. */
const THIRST = 0.115

function Root() {
  const [shows, setShows] = createSignal(SHOWS)
  const [picked, setPicked] = createSignal('Toulouse')
  const [fuel, setFuel] = createSignal(1.72)
  const next = shows().find((s) => s.at > now) ?? SHOWS[0]
  const last = SHOWS[SHOWS.length - 1]
  const show = createMemo(() => shows().find((s) => s.city === picked()) ?? next)
  const full = () => show().sold >= show().of
  const past = () => show().at < now
  const sold = createMemo(() => shows().reduce((sum, s) => sum + s.sold, 0))
  const km = SHOWS.reduce((sum, s) => sum + s.km, 0)

  const act = () => {
    if (full()) {
      const { city, of } = show()
      setShows(shows().map((s) => (s.city === city ? { ...s, of: of * 2 } : s)))
      iii.ui.toast(`A second night in ${city}`)
    } else iii.ui.toast(`A post about ${show().city} goes out at six`)
  }

  return (
    <Page title="The Lanterns" subtitle="Winter tour, four people and a van">
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['next', 'road', 'city', 'cities', 'van']}
            layouts={[
              { rows: [{ each: ['next', 'road', 'cities', 'city', 'van'], min: 300 }] },
              {
                from: 720,
                rows: [
                  {
                    cells: [
                      { w: 4, tiles: ['next'] },
                      { w: 5, tiles: ['road'] },
                    ],
                  },
                  {
                    cells: [
                      { w: 4, tiles: ['city', 'van'] },
                      { w: 5, tiles: ['cities'] },
                    ],
                  },
                ],
              },
            ]}
          >
            <Card gap={4}>
              <Text role="small" tone="muted">{`${next.city}, ${next.hall}`}</Text>
              <Countdown until={next.at} size={58} />
              <Text tone="secondary">until the doors open</Text>
            </Card>
            <Card gap={16}>
              <Text role="strong">{`The road to ${last.city}`}</Text>
              <Road
                label={`Started ${dateOf(SHOWS[0].at)}, the last show is on ${dateOf(last.at)}`}
                hue="purple"
                from={SHOWS[0].at}
                lands={last.at}
                words={{ now: 'Today', lands: `${last.city}, ${dateOf(last.at)}` }}
              />
              <Text role="small" tone="muted">{`${km} km, ${sold()} people`}</Text>
            </Card>
            <Card gap={10}>
              <Row justify="spaceBetween">
                <Text role="heading">{show().city}</Text>
                <Badge variant={full() ? 'ok' : 'default'}>
                  {full() ? 'Sold out' : `${show().of - show().sold} left`}
                </Badge>
              </Row>
              <Meter values={[show().sold]} hues={['purple']} labels={['Sold']} max={show().of} thickness={12} />
              <Text role="small" tone="muted">
                {`${show().sold} of ${show().of} tickets for ${show().hall}`}
              </Text>
              <Button icon={full() ? 'plus' : 'megaphone'} visible={!past()} onPress={act}>
                {full() ? 'Add a second night' : 'Tell people about it'}
              </Button>
            </Card>
            <Card gap={12}>
              <Text role="strong">Every city</Text>
              <Spine
                labelWidth={52}
                gap={14}
                items={shows().map((s) => ({
                  label: dateOf(s.at),
                  mark: s.at < now ? ('done' as const) : s.city === next.city ? ('ask' as const) : ('dot' as const),
                  tone: s.at < now ? ('muted' as const) : ('default' as const),
                }))}
              >
                <For each={shows()}>
                  {(s) => (
                    <Card gap={6} selected={picked() === s.city} onPress={() => setPicked(s.city)}>
                      <Row justify="spaceBetween">
                        <Text role="strong">{s.city}</Text>
                        <Text role="small" tone="muted">{`${Math.round((s.sold / s.of) * 100)}%`}</Text>
                      </Row>
                      <Meter
                        values={[s.sold]}
                        hues={['purple']}
                        tones={[s.at < now ? 'faint' : null]}
                        labels={[`Sold in ${s.city}`]}
                        max={s.of}
                      />
                    </Card>
                  )}
                </For>
              </Spine>
            </Card>
            <Card gap={10}>
              <Row gap={8}>
                <Icon name="route" size={18} hue="teal" />
                <Text role="strong">What the van drinks</Text>
              </Row>
              <Text role="display" size={40}>{`€${Math.round(km * THIRST * fuel())}`}</Text>
              <Slider
                value={fuel()}
                min={1.2}
                max={2.4}
                step={0.01}
                hue="teal"
                label={`€${fuel().toFixed(2)}`}
                a11yLabel="Price of a litre"
                onChange={setFuel}
              />
              <Text role="small" tone="muted">{`${Math.round(km * THIRST)} litres for the whole tour`}</Text>
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
