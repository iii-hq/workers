/** What the iii app that runs this one draws, in order or before its turn. */
import { Button, Column, createSignal, defineApp, drawsCatalog, iii, Text } from '@iii-dev/native-ui'

function Root() {
  const [said, setSaid] = createSignal('')
  const pick = async () => {
    try {
      const { files } = await iii.files.pick({})
      setSaid(files.map((f) => f.name).join())
    } catch (err) {
      const { code, message } = err as { code: string; message: string }
      setSaid(`${code}: ${message}`)
    }
  }
  return (
    <Column>
      <Text testTag="draws" text={[9, 11, 12, 13].map((n) => `${n} ${drawsCatalog(n) ? 'yes' : 'no'}`).join(', ')} />
      <Text testTag="said" text={said()} />
      <Button testTag="pick" onPress={pick}>
        Add
      </Button>
    </Column>
  )
}

defineApp({ pages: { root: Root } })
