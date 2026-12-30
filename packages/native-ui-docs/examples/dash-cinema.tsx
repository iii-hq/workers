/**
 * A cinema's box office: every seat is a square to press. The rooms of the
 * evening are the tabs, the seats sold are full, yours are in colour, and the
 * button says what they cost.
 */
import {
  Blocks,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  type Hue,
  iii,
  Meter,
  Page,
  Row,
  Scroll,
  Segmented,
  Text,
} from '@iii-dev/native-ui'

const ROWS = ['A', 'B', 'C', 'D', 'E', 'F', 'G']
const SEATS = 12
const PRICE = 11

const FILMS: { at: string; film: string; about: string; hue: Hue; full: number }[] = [
  { at: '18:30', film: 'The Lighthouse Cat', about: 'For everybody, 88 min', hue: 'amber', full: 5 },
  { at: '20:45', film: 'Slow Trains', about: 'With subtitles, 124 min', hue: 'rose', full: 7 },
  { at: '23:10', film: 'It Came from the Attic', about: 'Not alone, 97 min', hue: 'purple', full: 3 },
]

/** The seats sold before we opened: the middle fills first. */
function soldAtFirst(full: number): string[] {
  return ROWS.flatMap((row, r) =>
    Array.from({ length: SEATS }, (_, s) => ({ id: `${row}${s + 1}`, s, r }))
      .filter(({ s }) => {
        const far = Math.abs(s - (SEATS - 1) / 2) + Math.abs(r - 4) * 1.1
        return far + ((s * 7 + r * 5) % 6) / 1.4 < full
      })
      .map((x) => x.id),
  )
}

function Root() {
  const [show, setShow] = createSignal(1)
  const [sold, setSold] = createSignal(FILMS.map((f) => soldAtFirst(f.full)))
  const [mine, setMine] = createSignal<string[]>([])
  const film = () => FILMS[show()]
  const taken = createMemo(() => new Set(sold()[show()]))
  const all = ROWS.length * SEATS

  const pick = (id: string) => {
    if (taken().has(id)) return
    setMine(mine().includes(id) ? mine().filter((s) => s !== id) : [...mine(), id])
  }
  const sell = () => {
    iii.ui.toast(`${mine().join(', ')} sold`)
    setSold(sold().map((s, i) => (i === show() ? [...s, ...mine()] : s)))
    setMine([])
  }

  return (
    <Page title="Cinema tonight" subtitle="Room 1">
      <Scroll weight={1}>
        <Column gap={18} padding={16}>
          <Segmented
            options={FILMS.map((f) => f.at)}
            selected={show()}
            onSelect={(i) => {
              setShow(i)
              setMine([])
            }}
          />
          <Column gap={2}>
            <Text role="title">{film().film}</Text>
            <Text tone="muted">{film().about}</Text>
          </Column>
          <Column gap={6} align="center">
            <Divider />
            <Text role="small" tone="muted">
              The screen
            </Text>
          </Column>
          <Column gap={6}>
            <For each={ROWS}>
              {(row) => (
                <Row gap={10} justify="center">
                  <Text role="small" tone="muted" width={12}>
                    {row}
                  </Text>
                  <Blocks
                    size="square"
                    side={21}
                    label={`Row ${row}`}
                    items={Array.from({ length: SEATS }, (_, s) => {
                      const id = `${row}${s + 1}`
                      const own = mine().includes(id)
                      return {
                        id,
                        state: taken().has(id) ? 'past' : own ? 'done' : 'todo',
                        hue: own ? film().hue : undefined,
                        label: `${id}, ${taken().has(id) ? 'sold' : own ? 'yours' : 'free'}`,
                      }
                    })}
                    onSelect={pick}
                  />
                </Row>
              )}
            </For>
          </Column>
          <Button kind="primary" enabled={mine().length > 0} onPress={sell}>
            {mine().length ? `Sell ${mine().length} for $${mine().length * PRICE}` : 'Pick a seat'}
          </Button>
          <Card gap={10}>
            <Row justify="spaceBetween">
              <Text role="strong">{`$${sold().reduce((n, s) => n + s.length, 0) * PRICE} tonight`}</Text>
              <Text role="small" tone="muted">{`${all - taken().size} seats left here`}</Text>
            </Row>
            <For each={FILMS}>
              {(f, i) => (
                <Row gap={10}>
                  <Text role="small" width={42}>
                    {f.at}
                  </Text>
                  <Meter weight={1} values={[sold()[i()].length]} hues={[f.hue]} labels={[f.film]} max={all} />
                </Row>
              )}
            </For>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
