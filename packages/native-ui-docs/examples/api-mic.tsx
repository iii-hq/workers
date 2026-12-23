/**
 * `iii.mic` records and sends the sound to a function of the worker. Without
 * `to`, the app keeps it (10 s at most) until `sendTo` says where it goes: the
 * recording starts at once, and the worker opens its session meanwhile.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  type IiiError,
  iii,
  type MicRecording,
  Page,
  Text,
  Waveform,
} from '@iii-dev/native-ui'

const WHY: Record<string, string> = {
  stopped: 'Stopped.',
  limit: 'A note has 60 s at most.',
  left: 'It ended because you left the page.',
  interrupted: 'A call took the microphone.',
  failed: 'The sound could not be sent.',
  denied: 'The microphone is off for this app.',
  busy: 'Another recording runs already.',
}

function Root() {
  const [recording, setRecording] = createSignal<MicRecording | null>(null)
  const [says, setSays] = createSignal('A note of up to 60 s.')

  const record = async () => {
    let started: MicRecording | undefined
    try {
      started = await iii.mic.start({ seconds: 60 })
      setRecording(started)
      setSays('Recording')
      const { id } = await iii.call<{ id: string }>('docs::notes::open', {})
      await started.sendTo({ fn: 'docs::notes::audio', args: { id, seq: '$seq', pcm16: '$pcm', last: '$last' } })
      // However it ends: this Stop, the app's own, the limit, a call.
      const { reason, seconds } = await started.done
      setSays(`${WHY[reason]} ${seconds.toFixed(1)} s are with the worker.`)
    } catch (err) {
      void started?.stop().catch(() => {})
      setSays(WHY[(err as IiiError).code] ?? 'It could not record.')
    }
    setRecording(null)
  }

  return (
    <Page title="iii.mic">
      <Column gap={12} padding={16}>
        <Card gap={12}>
          <Waveform source="mic" height={56} />
          <Text tone="secondary">{says()}</Text>
        </Card>
        {recording() ? (
          <Button kind="destructive" icon="circle-stop" onPress={() => void recording()?.stop()}>
            Stop
          </Button>
        ) : (
          <Button kind="primary" icon="mic" onPress={() => void record()}>
            Record a note
          </Button>
        )}
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
