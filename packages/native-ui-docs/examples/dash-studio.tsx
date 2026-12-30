/**
 * An episode as a wave. Playing moves the head along it, a chapter jumps, and
 * each thing worth cutting is a switch: what is cut leaves the length at
 * once, and playing skips it.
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
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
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

  return (
    <Page title="Podcast studio" subtitle="Crumbs, episode 31">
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
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
