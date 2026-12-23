/**
 * A file the worker has goes to the clipboard, to another app or to Downloads
 * without passing through the script: the app fetches it itself. All three
 * need a touch of the last minute, long enough to have the picture drawn
 * first. A copy and a save resolve when it is there: that is when to say
 * "Copied". `share` resolves when the system's sheet is shown, so there is
 * nothing to say; and `cancelled` is as if nothing had happened.
 */
import { Button, Column, createSignal, defineApp, type IiiError, iii, Page, Text } from '@iii-dev/native-ui'

const PICTURE = { fn: 'docs::shots::file', payload: { path: 'cart.webp' }, key: '9f2c1ab' }
const HTML = { fn: 'docs::shots::file', payload: { path: 'cart.html' }, key: '9f2c1ab' }

function Root() {
  const [said, setSaid] = createSignal('')
  const does = (what: Promise<unknown>, done: string) =>
    what.then(
      () => setSaid(done),
      (err: IiiError) => setSaid(err.code === 'cancelled' ? '' : err.message),
    )
  return (
    <Page title="Cart">
      <Column gap={8} padding={16}>
        <Button
          icon="copy"
          text="Copy as a picture"
          onPress={() => does(iii.clipboard.writeFile(PICTURE, 'image'), 'Copied')}
        />
        <Button
          icon="braces"
          text="Copy its HTML"
          onPress={() => does(iii.clipboard.writeFile(HTML, 'text'), 'Copied')}
        />
        <Button
          icon="share-2"
          text="Send to another app"
          onPress={() => does(iii.share({ file: PICTURE, filename: 'cart.webp' }), '')}
        />
        <Button
          icon="download"
          text="Save"
          onPress={() => does(iii.saveFile({ file: HTML, filename: 'cart.html' }), 'Saved')}
        />
        <Text tone="secondary">{said()}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
