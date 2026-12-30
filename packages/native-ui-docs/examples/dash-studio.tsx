/**
 * An episode as a wave. Playing moves the head along it, a chapter jumps, and
 * each thing worth cutting is a switch: what is cut leaves the length at
 * once, and playing skips it. A larger window has a wave for each voice, and
 * the words as they are said.
 */
import {
  Avatar,
  Badge,
  Card,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  type Hue,
  IconButton,
  iii,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  Switch,
  Text,
  Waveform,
} from '@iii-dev/native-ui'

/** Seconds of the whole recording. */
const LONG = 2874
const PEAKS = Array.from({ length: 220 }, (_, i) => {
  const talk = Math.abs(Math.sin(i * 0.9) * Math.sin(i * 0.23 + 2))
  const breath = i % 31 < 3 ? 0.08 : 1
  return Math.max(0.06, Math.min(1, (0.25 + talk * 0.75) * breath))
})

const CHAPTERS = [
  { at: 0, name: 'Hello, and the weather' },
  { at: 312, name: 'How bread learned to rise' },
  { at: 1105, name: 'A baker calls in' },
  { at: 1920, name: 'The worst loaf we ever made' },
  { at: 2540, name: 'Letters' },
]
const CUTS = [
  { id: 'dog', at: 486, long: 41, what: 'A dog barks' },
  { id: 'ums', at: 1250, long: 73, what: '58 times “um”' },
  { id: 'silence', at: 2130, long: 96, what: 'Someone looks for a recipe' },
]
const VOICES: { name: string; hue: Hue; share: number }[] = [
  { name: 'Noor', hue: 'purple', share: 46 },
  { name: 'Elio', hue: 'amber', share: 38 },
  { name: 'The caller', hue: 'teal', share: 16 },
]

const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`

/** Who talks when, a voice for each peak of the wave: the caller is on only in the third chapter. */
const WHO = PEAKS.map((_, i) => {
  const at = (i / PEAKS.length) * LONG
  const turn = Math.sin(i * 0.31) + Math.sin(i * 0.12 + 1)
  if (at > CHAPTERS[2].at && at < CHAPTERS[3].at && turn < 0.1) return 2
  return turn > 0 ? 0 : 1
})
const TRACKS = VOICES.map((_, v) => PEAKS.map((peak, i) => (WHO[i] === v ? peak : 0.02)))
const HUES: Hue[] = ['purple', 'amber', 'teal', 'rose', 'blue']
/** What is said, and when. */
const WORDS: { at: number; who: number; says: string }[] = [
  { at: 0, who: 0, says: 'It rains on the window, so you will hear that too. Hello!' },
  { at: 330, who: 1, says: 'Nobody invented bread. Somebody forgot a bowl of porridge.' },
  { at: 455, who: 0, says: 'And the next morning it had grown.' },
  { at: 527, who: 1, says: 'That was Biscuit. He is against yeast.' },
  { at: 820, who: 0, says: 'So the first baker was somebody who did not throw it away.' },
  { at: 1130, who: 2, says: 'I have baked at four in the morning for thirty years.' },
  { at: 1360, who: 0, says: 'And what do you eat at home?' },
  { at: 1420, who: 2, says: 'Toast. From the shop across the street.' },
  { at: 1960, who: 1, says: 'Ours had salt in it twice. We counted later.' },
  { at: 2240, who: 0, says: 'The birds would not have it either.' },
  { at: 2560, who: 1, says: 'Marta writes: can I freeze a sourdough? You can.' },
]

function Root() {
  const [at, setAt] = createSignal(486 - 30)
  const [playing, setPlaying] = createSignal(false)
  const [cut, setCut] = createSignal<Record<string, boolean>>({ dog: true })
  onMount(() => {
    // Twenty seconds of the episode each second: enough to see it move.
    const timer = setInterval(() => {
      if (!playing()) return
      const next = at() + 2
      const skip = CUTS.find((c) => cut()[c.id] && next >= c.at && next < c.at + c.long)
      if (next >= LONG) setPlaying(false)
      setAt(Math.min(LONG, skip ? skip.at + skip.long : next))
    }, 100)
    onCleanup(() => clearInterval(timer))
  })
  const length = createMemo(() => CUTS.reduce((n, c) => n - (cut()[c.id] ? c.long : 0), LONG))
  const chapter = createMemo(() => CHAPTERS.filter((c) => c.at <= at()).length - 1)

  /** A computer's window is an editing desk: a track for each voice, and the words under them. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const head = () => Math.min(PEAKS.length - 1, Math.floor((at() / LONG) * PEAKS.length))
  const line = createMemo(() => WORDS.filter((w) => w.at <= at()).length - 1)

  const Small = () => (
    <Scroll weight={1}>
      <Column gap={16} padding={16}>
        <Card gap={14}>
          <Column gap={2}>
            <Text role="small" tone="muted">{`Chapter ${chapter() + 1}`}</Text>
            <Text role="heading">{CHAPTERS[chapter()].name}</Text>
          </Column>
          <Waveform
            height={112}
            peaks={PEAKS}
            hue="purple"
            progress={at() / LONG}
            markers={CHAPTERS.slice(1).map((c) => c.at / LONG)}
            onSelect={(to) => setAt(Math.round(to * LONG))}
            a11yLabel="The episode"
          />
          <Row justify="spaceBetween">
            <Text role="code">{clock(at())}</Text>
            <Row gap={4}>
              <IconButton
                icon="chevron-left"
                label="The chapter before"
                onPress={() => setAt(CHAPTERS[Math.max(0, chapter() - 1)].at)}
              />
              <IconButton
                icon={playing() ? 'pause' : 'play'}
                label={playing() ? 'Pause' : 'Play'}
                size={52}
                active
                tone="default"
                onPress={() => setPlaying(!playing())}
              />
              <IconButton
                icon="chevron-right"
                label="The next chapter"
                onPress={() => setAt(CHAPTERS[Math.min(CHAPTERS.length - 1, chapter() + 1)].at)}
              />
            </Row>
            <Text role="code" tone="muted">
              {clock(length())}
            </Text>
          </Row>
        </Card>

        <Card gap={12}>
          <Row justify="spaceBetween">
            <Text role="strong">Cut these?</Text>
            <Badge variant="ok">{`${clock(LONG - length())} shorter`}</Badge>
          </Row>
          <For each={CUTS}>
            {(c) => (
              <Row gap={12}>
                <Column weight={1} gap={0}>
                  <Text>{c.what}</Text>
                  <Text role="small" tone="muted">{`${c.long} s, at ${clock(c.at)}`}</Text>
                </Column>
                <IconButton icon="play" label={`Hear ${c.what}`} onPress={() => setAt(c.at)} />
                <Switch
                  checked={!!cut()[c.id]}
                  a11yLabel={c.what}
                  onChange={(on) => setCut({ ...cut(), [c.id]: on })}
                />
              </Row>
            )}
          </For>
        </Card>

        <Card gap={4}>
          <For each={CHAPTERS}>
            {(c, i) => (
              <Column gap={0}>
                <Divider visible={i() > 0} />
                <Row gap={12} padding={[9, 0]}>
                  <Text role="code" tone="muted" width={48}>
                    {clock(c.at)}
                  </Text>
                  <Text
                    role={chapter() === i() ? 'strong' : 'body'}
                    weight={1}
                    maxLines={1}
                    onPress={() => {
                      setAt(c.at)
                      setPlaying(true)
                    }}
                  >
                    {c.name}
                  </Text>
                </Row>
              </Column>
            )}
          </For>
        </Card>

        <Card gap={12}>
          <Text role="strong">Who talks</Text>
          <Meter
            values={VOICES.map((v) => v.share)}
            hues={VOICES.map((v) => v.hue)}
            labels={VOICES.map((v) => v.name)}
            thickness={18}
          />
          <Row gap={16} wrap>
            <For each={VOICES}>
              {(v) => (
                <Row gap={8}>
                  <Avatar name={v.name} hue={v.hue} size={28} />
                  <Text role="small">{`${v.name}, ${v.share}%`}</Text>
                </Row>
              )}
            </For>
          </Row>
        </Card>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Column height={tall()} gap={14} padding={16}>
        <Row gap={18}>
          <IconButton
            icon={playing() ? 'pause' : 'play'}
            label={playing() ? 'Pause' : 'Play'}
            size={60}
            active
            tone="default"
            onPress={() => setPlaying(!playing())}
          />
          <Text role="display" size={56} width={170}>
            {clock(at())}
          </Text>
          <Column weight={1} gap={0}>
            <Text role="heading">{CHAPTERS[chapter()].name}</Text>
            <Text role="small" tone="muted">{`Chapter ${chapter() + 1} of ${CHAPTERS.length}`}</Text>
          </Column>
          <Column gap={0} align="end">
            <Text role="heading">{clock(length())}</Text>
            <Text role="small" tone="success">{`${clock(LONG - length())} shorter`}</Text>
          </Column>
        </Row>
        <Row gap={16}>
          <Text role="small" tone="muted" width={150}>
            Chapters
          </Text>
          <Meter
            weight={1}
            values={CHAPTERS.map((c, i) => (CHAPTERS[i + 1]?.at ?? LONG) - c.at)}
            hues={HUES}
            labels={CHAPTERS.map((c) => c.name)}
            thickness={20}
            selected={chapter()}
            onSelect={(i) => setAt(CHAPTERS[i].at)}
          />
        </Row>
        <For each={VOICES}>
          {(v, i) => (
            <Row gap={16}>
              <Row width={150} gap={10}>
                <Avatar name={v.name} hue={v.hue} size={36} status={WHO[head()] === i() ? 'ok' : undefined} />
                <Column weight={1} gap={0}>
                  <Text role="strong">{v.name}</Text>
                  <Text role="small" tone="muted">{`${v.share}% of it`}</Text>
                </Column>
              </Row>
              <Waveform
                weight={1}
                height={Math.floor((tall() - 380) / 3)}
                peaks={TRACKS[i()]}
                hue={v.hue}
                progress={at() / LONG}
                markers={CHAPTERS.slice(1).map((c) => c.at / LONG)}
                onSelect={(to) => setAt(Math.round(to * LONG))}
                a11yLabel={`When ${v.name} talks`}
              />
            </Row>
          )}
        </For>
        <Row weight={1} gap={24} align="stretch">
          <Column weight={1} gap={0} justify="center">
            <For each={[-1, 0, 1, 2]}>
              {(by) => {
                const said = () => WORDS[line() + by]
                return (
                  <Row gap={14} height={by === 0 ? 56 : 36}>
                    <Text role="code" tone="muted" width={52}>
                      {said() ? clock(said().at) : ''}
                    </Text>
                    <Text
                      weight={1}
                      role={by === 0 ? 'title' : 'body'}
                      tone={by === 0 ? 'default' : 'muted'}
                      maxLines={2}
                      onPress={() => said() && setAt(said().at)}
                    >
                      {said()?.says ?? ''}
                    </Text>
                  </Row>
                )
              }}
            </For>
          </Column>
          <Column width={roomy() ? 360 : 290} gap={0} justify="center">
            <For each={CUTS}>
              {(c) => (
                <Row gap={12} height={54}>
                  <Column weight={1} gap={0}>
                    <Text role="strong">{c.what}</Text>
                    <Text role="small" tone="muted">{`${c.long} s, at ${clock(c.at)}`}</Text>
                  </Column>
                  <IconButton icon="play" label={`Hear ${c.what}`} onPress={() => setAt(c.at)} />
                  <Text role="small" tone={cut()[c.id] ? 'default' : 'muted'}>
                    {cut()[c.id] ? 'Cut' : 'Stays'}
                  </Text>
                  <Switch
                    checked={!!cut()[c.id]}
                    a11yLabel={`Cut ${c.what}`}
                    onChange={(on) => setCut({ ...cut(), [c.id]: on })}
                  />
                </Row>
              )}
            </For>
          </Column>
        </Row>
      </Column>
    </Scroll>
  )

  return (
    <Page title="Podcast studio" subtitle="Crumbs, episode 31">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
