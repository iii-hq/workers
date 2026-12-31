/**
 * The people who wait for an answer, longest first, each with the time that
 * is left on a bar that runs out. Beside them, the one that is open, with an
 * answer an agent wrote: send it, or change a word. A larger window shows
 * what was said before, and a computer who they are.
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
  Divider,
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
  /** What was said before, theirs and ours, and what the shop knows of them. */
  before: [who: 'them' | 'us', text: string][]
  facts: [name: string, value: string][]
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
    before: [
      ['them', 'Hi! I ordered the blue lamp, order 4471.'],
      ['us', 'It left this morning, and it is with you on Friday.'],
      ['them', 'Lovely. My daughter counts the days.'],
    ],
    facts: [
      ['With us since', 'March 2021'],
      ['Orders', '14'],
      ['Last one', 'Blue lamp, $62'],
      ['Charged', '$62, twice'],
    ],
  },
  {
    id: 'tomas',
    name: 'Tomás Rey',
    hue: 'amber',
    about: 'Can’t sign in',
    says: 'The code never arrives. I tried three times, also in the spam folder.',
    answer: 'Your address had a typo from the day you signed up. I fixed it, and a fresh code is on its way.',
    waited: 34,
    before: [
      ['them', 'I made an account yesterday, and now it does not know me.'],
      ['us', 'Welcome back! Type the code we sent to your email.'],
    ],
    facts: [
      ['With us since', 'Yesterday'],
      ['Orders', 'None yet'],
      ['Email', 'tomas@gmial.com'],
      ['Codes sent', '3'],
    ],
  },
  {
    id: 'aiko',
    name: 'Aiko Mori',
    hue: 'blue',
    about: 'Invoice with a new name',
    says: 'We changed our company’s name. Could the December invoice carry the new one?',
    answer: 'Done: the December invoice has the new name, and so will every one after it.',
    waited: 21,
    before: [
      ['them', 'Can I have the invoices by email from now on?'],
      ['us', 'Sure. They come on the first of each month.'],
      ['them', 'Perfect, thank you.'],
    ],
    facts: [
      ['With us since', 'June 2019'],
      ['Orders', '203'],
      ['Company', 'Mori & Daughters'],
      ['Next invoice', 'January 1'],
    ],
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
    before: [
      ['them', 'Do you have the green one in a larger size?'],
      ['us', 'We do. Try the search: it knows sizes since this week.'],
      ['us', 'Your parcel is at the door. Was everything all right?'],
    ],
    facts: [
      ['With us since', 'August 2024'],
      ['Orders', '6'],
      ['Searches', '41 this week'],
      ['Stars given', '5 of 5'],
    ],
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

  /** A computer's window has the queue, the talk and the person side by side, each as tall as it is. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000

  const Small = () => (
    <Scroll weight={1}>
      <Column padding={16}>
        <Tiles
          ids={['kept', 'answered', 'queue', 'open']}
          layouts={[{ rows: [{ each: ['kept', 'answered'], min: 140 }, { each: ['open'] }, { each: ['queue'] }] }]}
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
  )

  const Large = () => (
    <Row weight={1} gap={0} align="stretch">
      <Scroll width={roomy() ? 300 : 260}>
        <Column gap={10} padding={12}>
          <Show when={left().length === 0}>
            <EmptyState icon="coffee" title="Nobody waits" description="Go and have a coffee." />
          </Show>
          <For each={left()}>
            {(p) => (
              <Card gap={10} selected={open()?.id === p.id} onPress={() => setPicked(p.id)}>
                <Row gap={12}>
                  <Avatar name={p.name} hue={p.hue} size={44} />
                  <Column weight={1} gap={1}>
                    <Text role={open()?.id === p.id ? 'strong' : 'body'}>{p.name}</Text>
                    <Text role="small" tone="muted" maxLines={1}>
                      {p.about}
                    </Text>
                  </Column>
                  <Text role="small" tone={p.waited > 45 ? 'attention' : 'muted'}>{`${p.waited} min`}</Text>
                </Row>
                <Text role="small" tone="muted" maxLines={2}>
                  {p.says}
                </Text>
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
      </Scroll>
      <Divider vertical />
      <Column weight={1} gap={14} padding={20}>
        <Column weight={1} gap={12} justify={open() ? 'end' : 'center'}>
          <For each={open()?.before ?? []}>
            {([who, text]) => (
              <Column align={who === 'us' ? 'end' : 'start'}>
                <Card tone={who === 'us' ? 'accent' : 'default'}>
                  <Text>{text}</Text>
                </Card>
              </Column>
            )}
          </For>
          <Row justify="center" visible={!!open()}>
            <Text role="small" tone="muted">
              {`${open()?.waited} minutes ago`}
            </Text>
          </Row>
          <Row gap={12} align="end" visible={!!open()}>
            <Avatar name={open()?.name ?? ''} hue={open()?.hue ?? 'none'} size={36} />
            <Card weight={1}>
              <Text role="title">{open()?.says ?? ''}</Text>
            </Card>
            <Text width={60}> </Text>
          </Row>
          <Show when={!open()}>
            <EmptyState icon="circle-check" title="All answered" description="The next one opens here." />
          </Show>
        </Column>
        <TextField visible={!!open()} label="Otto wrote an answer" value={text()} onChange={setText} lines={4} />
        <Row gap={8} visible={!!open()}>
          <Button kind="primary" icon="send" onPress={send}>
            Send it
          </Button>
          <Button kind="ghost" onPress={() => setText('')}>
            Write my own
          </Button>
        </Row>
      </Column>
      <Divider vertical visible={roomy()} />
      <Column width={270} gap={14} padding={20} visible={roomy()}>
        <Column align="center" gap={8} visible={!!open()}>
          <Avatar name={open()?.name ?? ''} hue={open()?.hue ?? 'none'} size={84} />
          <Text role="heading">{open()?.name ?? ''}</Text>
          <Badge visible={!!open()?.mood} variant={open()?.mood === 'Happy' ? 'ok' : 'warn'}>
            {open()?.mood ?? ''}
          </Badge>
        </Column>
        <Column gap={0}>
          <For each={open()?.facts ?? []}>
            {([name, value]) => (
              <Column gap={0}>
                <Divider />
                <Row height={40} justify="spaceBetween">
                  <Text role="small" tone="muted">
                    {name}
                  </Text>
                  <Text role="smallStrong">{value}</Text>
                </Row>
              </Column>
            )}
          </For>
        </Column>
        <Column weight={1} />
        <Row gap={12}>
          <Gauge value={0.94} hue="teal" size={76} />
          <Column weight={1} gap={0}>
            <Text role="strong">Within the hour</Text>
            <Text role="small" tone="muted">
              this week
            </Text>
          </Column>
        </Row>
        <Stat
          label="Answered today"
          value={String(answered())}
          hue="blue"
          detail="6 more than Monday"
          series={[2, 5, 9, 7, 4, 6, answered() - 33]}
          seriesKind="bar"
        />
      </Column>
    </Row>
  )

  return (
    <Page title="Support desk" subtitle={`${left().length} people wait`}>
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
