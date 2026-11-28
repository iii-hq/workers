/**
 * Waveform draws a recording's loudness (`peaks`), the played part in its hue
 * and a playhead (`progress`), with `markers`. A tap or a drag is `onSelect(fraction)`: a seek.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  onCleanup,
  Page,
  Row,
  Scroll,
  Text,
  Waveform,
} from '@iii-dev/native-ui'

/** A deterministic loudness envelope: two phrases and a pause. */
function peaks(n: number, seed = 0.37): number[] {
  const out: number[] = []
  for (let i = 0; i < n; i++) {
    const t = i / n
    const phrase = t < 0.42 || t > 0.55 ? 1 : 0.08
    const wobble = 0.55 + 0.45 * Math.abs(Math.sin(i * seed) * Math.cos(i * 0.11))
    out.push(Math.round(phrase * wobble * 100) / 100)
  }
  return out
}

const VOICE = peaks(240)
const LENGTH = 42 // seconds

const clock = (fraction: number) => {
  const s = Math.round(fraction * LENGTH)
  return `0:${String(s).padStart(2, '0')}`
}

function Root() {
  const [progress, setProgress] = createSignal(0.3)
  const [playing, setPlaying] = createSignal(false)
  let timer: number | undefined
  const stop = () => {
    clearInterval(timer)
    setPlaying(false)
  }
  const play = () => {
    if (playing()) return stop()
    if (progress() >= 1) setProgress(0)
    setPlaying(true)
    timer = setInterval(() => {
      const next = Math.min(1, progress() + 0.1 / LENGTH)
      setProgress(next)
      if (next >= 1) stop()
    }, 100)
  }
  onCleanup(() => clearInterval(timer))
  return (
    <Page title="Waveform">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={8}>
            <Waveform height={56} peaks={VOICE} progress={progress()} markers={[0.6]} onSelect={setProgress} />
            <Row align="center" gap={8}>
              <Button small kind="primary" icon={playing() ? 'pause' : 'play'} onPress={play}>
                {playing() ? 'Pause' : 'Play'}
              </Button>
              <Text role="code" weight={1}>
                {`${clock(progress())} / ${clock(1)}`}
              </Text>
              <Text role="small" tone="muted">
                A marker at 0:25
              </Text>
            </Row>
          </Card>
          <Text role="micro" tone="muted">
            No progress: all in the hue
          </Text>
          <Waveform height={28} peaks={peaks(80, 0.21)} hue="teal" />
          <Waveform height={28} peaks={peaks(80, 0.53)} hue="rose" />
          <Waveform height={28} peaks={peaks(80, 0.71)} hue="amber" />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
