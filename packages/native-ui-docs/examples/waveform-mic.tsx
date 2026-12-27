/**
 * `source="mic"` draws the recording that runs (iii.mic), by the app itself:
 * the sound never reaches the script. Here it is held to talk: a finger can let
 * go before `start` answers, so the promise is what is kept.
 */
import {
  Column,
  createSignal,
  defineApp,
  type HoldPhase,
  IconButton,
  type IiiError,
  iii,
  type MicRecording,
  Page,
  Text,
  Waveform,
} from '@iii-dev/native-ui'

let turns = 0

function Root() {
  const [says, setSays] = createSignal('Hold to talk.')
  let recording: Promise<MicRecording> | undefined

  const talk = async (started: Promise<MicRecording>) => {
    try {
      const { reason, seconds } = await (await started).done
      setSays(`${seconds.toFixed(1)} s went to the worker (${reason}).`)
    } catch (err) {
      setSays((err as IiiError).code === 'denied' ? 'The microphone is off for this app.' : 'It could not record.')
    }
  }
  const hold = (phase: HoldPhase) => {
    if (phase === 'start') {
      // docs::voice::audio { turn, seq, pcm16, last }: 16-bit PCM at 16 kHz, a call each 200 ms.
      const args = { turn: ++turns, seq: '$seq', pcm16: '$pcm', last: '$last' }
      recording = iii.mic.start({ to: { fn: 'docs::voice::audio', args } })
      setSays('Listening. Let go to send.')
      void talk(recording)
    }
    if (phase === 'release' || phase === 'cancel')
      void recording?.then(
        (r) => r.stop(),
        () => {},
      )
  }

  return (
    <Page title="Waveform">
      <Column gap={20} padding={[32, 16]} align="center">
        <Waveform source="mic" height={64} width={-1} />
        <IconButton icon="mic" label="Hold to talk" size={72} onHold={hold} />
        <Text tone="secondary">{says()}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
