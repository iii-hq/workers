/** Catalogue 7, files that go out: the clipboard, another app, Downloads. */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  type HostFile,
  type IiiError,
  iii,
  Page,
  Text,
} from '@iii-dev/native-ui'

const file = (path: string, key?: string): HostFile => ({
  fn: 'demo::file',
  payload: { path },
  ...(key ? { key } : {}),
})

function Root() {
  const [said, setSaid] = createSignal('')
  const button = (tag: string, ask: () => Promise<unknown>) => (
    <Button
      testTag={tag}
      text={tag}
      onPress={() =>
        void ask().then(
          (answer) => setSaid(`${tag} ${JSON.stringify(answer ?? null)}`),
          (err: IiiError) => setSaid(`${tag} ${err.code}`),
        )
      }
    />
  )
  return (
    <Page title="Payment">
      <Column>
        {button('image', () => iii.clipboard.writeFile(file('pay.png', 'p4'), 'image'))}
        {button('html', () => iii.clipboard.writeFile(file('pay.html'), 'text'))}
        {button('gone', () => iii.clipboard.writeFile(file('gone.png'), 'image'))}
        {button('twice', () => {
          void iii.clipboard.writeFile(file('pay.png'), 'image').catch((err: IiiError) => setSaid(`first ${err.code}`))
          return iii.clipboard.writeText('Payment')
        })}
        {button('share', () => iii.share({ file: file('pay.png', 'p4'), filename: 'Payment.png' }))}
        {button('save', () => iii.saveFile({ file: file('pay.html'), filename: 'Payment.html', mime: 'text/html' }))}
        <Text testTag="said">{said()}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
