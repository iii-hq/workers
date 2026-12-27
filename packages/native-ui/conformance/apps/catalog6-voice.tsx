/** Catalogue 6, the app's own: a conversation started and one opened, a recording and what the host draws of it. */
import {
  Button,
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

function Root() {
  const [said, setSaid] = createSignal<string[]>([])
  const say = (line: string) => setSaid((all) => [...all, line])
  let recording: MicRecording | undefined
  const record = async () => {
    try {
      recording = await iii.mic.start({ seconds: 30, chunkMs: 500 })
      say(`rate ${recording.rate}`)
      void recording.done.then((d) => say(`${d.reason} ${d.seconds}`))
      await recording.sendTo({
        fn: 'demo::sound',
        args: { id: 'd1', chunk: { seq: '$seq', pcm16: '$pcm' }, last: '$last' },
      })
    } catch (err) {
      say((err as IiiError).code)
    }
  }
  return (
    <Page title="Voice">
      <Column gap={16}>
        <Waveform testTag="wave" source="mic" hue="none" />
        <Button testTag="record" text="Record" onPress={() => void record()} />
        <Button testTag="stop" text="Stop" onPress={() => void recording?.stop()} />
        <Button
          testTag="ask"
          text="Ask an agent"
          onPress={() => void iii.chat.start('Look at #482').then((opened) => say(`start ${opened}`))}
        />
        <Button
          testTag="open"
          text="Open the conversation"
          onPress={() => void iii.chat.open('gone').then((opened) => say(`open ${opened}`))}
        />
        <Text testTag="said">{said().join(', ')}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
