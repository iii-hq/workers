/**
 * The people who wait for an answer, longest first, each with the time that
 * is left on a bar that runs out. Beside them, the one that is open, with an
 * answer an agent wrote: send it, or change a word.
 */
import {
  Avatar,
  Badge,
  Button,
  Card,
  Column,
  Countdown,
  createEffect,
  createMemo,
  createSignal,
  defineApp,
  EmptyState,
  For,
  Gauge,
  type Hue,
  iii,
  on,
  Page,
  Row,
  Scroll,
  Show,
  Stat,
  Text,
  TextField,
  Tiles,
} from '@iii-dev/native-ui'

const MIN = 60_000
const PROMISE = 60 * MIN

interface Person {
  id: string
  name: string
  hue: Hue
  about: string
  says: string
  answer: string
  /** Minutes they have waited. */
  waited: number
  mood?: string
}

const PEOPLE: Person[] = [
  {
    id: 'lena',
    name: 'Lena Voss',
    hue: 'rose',
    about: 'Charged twice',
    says: 'I paid once and my card was charged twice. I need the second one back before my rent goes out tomorrow.',
    answer: 'You’re right, there are two charges. I sent the second one back just now: your bank shows it by tonight.',
    waited: 52,
    mood: 'Worried',
  },
  {
    id: 'tomas',
    name: 'Tomás Rey',
    hue: 'amber',
    about: 'Can’t sign in',
    says: 'The code never arrives. I tried three times, also in the spam folder.',
    answer: 'Your address had a typo from the day you signed up. I fixed it, and a fresh code is on its way.',
    waited: 34,
  },
  {
    id: 'aiko',
    name: 'Aiko Mori',
    hue: 'blue',
    about: 'Invoice with a new name',
    says: 'We changed our company’s name. Could the December invoice carry the new one?',
    answer: 'Done: the December invoice has the new name, and so will every one after it.',
    waited: 21,
  },
  {
    id: 'sam',
    name: 'Sam Okoro',
    hue: 'teal',
    about: 'A kind word',
    says: 'No problem at all. I just wanted to say the new search is lovely.',
    answer: 'You made our morning. I passed it on to Pip, who built it.',
    waited: 6,
    mood: 'Happy',
  },
]

function Root() {
  const opened = Date.now()
  const [left, setLeft] = createSignal(PEOPLE)
  const [picked, setPicked] = createSignal(PEOPLE[0].id)
  const [answered, setAnswered] = createSignal(38)
  const open = createMemo(() => left().find((p) => p.id === picked()) ?? left()[0])
  const [text, setText] = createSignal(PEOPLE[0].answer)
  createEffect(on(open, (p) => setText(p?.answer ?? '')))

  const send = () => {
    const who = open()
    if (!who) return
    setLeft(left().filter((p) => p.id !== who.id))
    setAnswered((n) => n + 1)
    iii.ui.toast(`Sent to ${who.name}`)
  }

  return (
    <Page title="Support desk" subtitle={`${left().length} people wait`}>
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['kept', 'answered', 'queue', 'open']}
            layouts={[
              { rows: [{ each: ['kept', 'answered'], min: 140 }, { each: ['open'] }, { each: ['queue'] }] },
              {
                from: 720,
                rows: [
                  {
                    cells: [
                      { width: 320, tiles: ['queue'] },
                      { tiles: ['open'] },
                      { width: 180, tiles: ['kept', 'answered'] },
                    ],
                  },
                ],
              },
            ]}
          >
            <Card gap={6}>
              <Text role="smallStrong">Within the hour</Text>
              <Row justify="center">
                <Gauge kind="half" value={0.94} hue="teal" size={128} label="this week" />
              </Row>
            </Card>
            <Stat
              label="Answered today"
              value={String(answered())}
              hue="blue"
              detail="6 more than Monday"
              series={[2, 5, 9, 7, 4, 6, answered() - 33]}
              seriesKind="bar"
            />
            <Column gap={8}>
              <Show when={left().length === 0}>
                <EmptyState icon="coffee" title="Nobody waits" description="Go and have a coffee." />
              </Show>
              <For each={left()}>
                {(p) => (
                  <Card gap={8} selected={open()?.id === p.id} onPress={() => setPicked(p.id)}>
                    <Row gap={10}>
                      <Avatar name={p.name} hue={p.hue} size={36} />
                      <Column weight={1} gap={1}>
                        <Text role="smallStrong">{p.name}</Text>
                        <Text role="small" tone="muted" maxLines={1}>
                          {p.about}
                        </Text>
                      </Column>
                      <Text role="small" tone={p.waited > 45 ? 'attention' : 'muted'}>{`${p.waited} min`}</Text>
                    </Row>
                    <Countdown
                      kind="bar"
                      from={opened - p.waited * MIN}
                      until={opened + PROMISE - p.waited * MIN}
                      tone={p.waited > 45 ? 'attention' : 'secondary'}
                    />
                  </Card>
                )}
              </For>
            </Column>
            <Card gap={14}>
              <Row gap={12}>
                <Avatar name={open()?.name ?? 'Nobody'} hue={open()?.hue ?? 'none'} size={44} />
                <Column weight={1} gap={1}>
                  <Text role="heading">{open()?.name ?? 'All answered'}</Text>
                  <Text role="small" tone="muted">
                    {open()?.about ?? 'The next one opens here'}
                  </Text>
                </Column>
                <Badge visible={!!open()?.mood} variant={open()?.mood === 'Happy' ? 'ok' : 'warn'}>
                  {open()?.mood ?? ''}
                </Badge>
              </Row>
              <Text role="large">{open()?.says ?? ''}</Text>
              <TextField visible={!!open()} label="Otto wrote an answer" value={text()} onChange={setText} lines={4} />
              <Row gap={8} visible={!!open()}>
                <Button kind="primary" icon="send" onPress={send}>
                  Send it
                </Button>
                <Button kind="ghost" onPress={() => setText('')}>
                  Write my own
                </Button>
              </Row>
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
