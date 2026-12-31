/**
 * A cinema's box office: every seat is a square to press. The rooms of the
 * evening are the tabs, the seats sold are full, yours are in colour, and the
 * button says what they cost. A computer has the films, the room and the
 * order side by side.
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
  Icon,
  IconButton,
  iii,
  Meter,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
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

  /** A computer's window has the three films, the room and the order side by side. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const aside = () => (roomy() ? 270 : 200)
  const side = () => Math.min(42, Math.floor((iii.env.width - aside() * 2 - 80 - 60 - 55) / SEATS))
  const open = (i: number) => {
    setShow(i)
    setMine([])
  }

  const Small = () => (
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
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall()} gap={24} padding={16} align="stretch">
        <Column width={aside()} gap={12}>
          <For each={FILMS}>
            {(f, i) => (
              <Card weight={1} gap={6} selected={show() === i()} onPress={() => open(i())}>
                <Text role="display" size={36} tone={show() === i() ? 'default' : 'muted'}>
                  {f.at}
                </Text>
                <Text role="heading">{f.film}</Text>
                <Text role="small" tone="muted">
                  {f.about}
                </Text>
                <Column weight={1} />
                <Meter values={[sold()[i()].length]} hues={[f.hue]} labels={[f.film]} max={all} thickness={12} />
                <Text role="small" tone="muted">{`${all - sold()[i()].length} seats left`}</Text>
              </Card>
            )}
          </For>
        </Column>
        <Column weight={1} gap={26} justify="center">
          <Column gap={10} align="center">
            <Meter width={side() * 11} values={[1]} hues={[film().hue]} labels={['The screen']} thickness={10} />
            <Text role="small" tone="muted">
              The screen
            </Text>
          </Column>
          <Column gap={roomy() ? 8 : 5}>
            <For each={ROWS}>
              {(row) => (
                <Row gap={14} justify="center">
                  <Text role="strong" tone="muted" width={14}>
                    {row}
                  </Text>
                  <Blocks
                    size="square"
                    side={side()}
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
                  <Text width={14}> </Text>
                </Row>
              )}
            </For>
          </Column>
          <Row gap={20} justify="center">
            <For each={['Free', 'Yours', 'Sold']}>
              {(word, i) => (
                <Row gap={8}>
                  <Blocks
                    size="square"
                    side={14}
                    label={word}
                    items={[
                      { state: (['todo', 'done', 'past'] as const)[i()], hue: i() === 1 ? film().hue : undefined },
                    ]}
                  />
                  <Text role="small" tone="muted">
                    {word}
                  </Text>
                </Row>
              )}
            </For>
          </Row>
        </Column>
        <Column width={aside()} gap={12}>
          <Card weight={1} gap={10}>
            <Text role="heading">{`${film().at}, room 1`}</Text>
            <Text role="small" tone="muted">
              {film().film}
            </Text>
            <Divider />
            <Show
              when={mine().length}
              fallback={
                <Column weight={1} gap={8} align="center" justify="center">
                  <Icon name="hand" size={28} tone="muted" />
                  <Text tone="muted" align="center">
                    Pick a seat
                  </Text>
                </Column>
              }
            >
              <Scroll weight={1} gap={4}>
                <For each={mine()}>
                  {(id) => (
                    <Row gap={10}>
                      <Text role="strong" weight={1}>{`Row ${id[0]}, seat ${id.slice(1)}`}</Text>
                      <Text tone="muted">{`$${PRICE}`}</Text>
                      <IconButton icon="x" label={`Leave ${id}`} onPress={() => pick(id)} />
                    </Row>
                  )}
                </For>
              </Scroll>
            </Show>
            <Divider />
            <Row justify="spaceBetween" align="end">
              <Text tone="muted" padding={[0, 0, 6, 0]}>
                Together
              </Text>
              <Text role="display" size={40}>{`$${mine().length * PRICE}`}</Text>
            </Row>
            <Button kind="primary" enabled={mine().length > 0} onPress={sell}>
              {mine().length > 1 ? `Sell the ${mine().length}` : 'Sell it'}
            </Button>
          </Card>
          <Card gap={2}>
            <Text role="small" tone="muted">
              Tonight, so far
            </Text>
            <Text role="title">{`$${sold().reduce((n, s) => n + s.length, 0) * PRICE}`}</Text>
          </Card>
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Cinema tonight" subtitle="Room 1">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
