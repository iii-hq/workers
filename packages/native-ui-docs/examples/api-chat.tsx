/**
 * `iii.chat` opens the app's Chat: `start` at a new conversation with a text in
 * its field, that the person reads and sends, `open` at one that exists. Both
 * resolve false when there is none to open.
 */
import { Button, Column, createSignal, defineApp, iii, Page, Text } from '@iii-dev/native-ui'

const ASK = 'The run 1042 of acme/shop failed at "Press Pay". Look at the recording and say why.'

function Root() {
  const [says, setSays] = createSignal('')
  const ask = async () => {
    if (!(await iii.chat.start(ASK))) setSays('This environment has no Chat.')
  }
  const open = async () => {
    if (!(await iii.chat.open('demo-session'))) setSays('That conversation is gone.')
  }
  return (
    <Page title="iii.chat">
      <Column gap={12} padding={16}>
        <Button kind="primary" icon="message-square-plus" onPress={() => void ask()}>
          Ask an agent about it
        </Button>
        <Button icon="message-square" onPress={() => void open()}>
          The conversation that made it
        </Button>
        <Text tone="secondary">{says()}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
