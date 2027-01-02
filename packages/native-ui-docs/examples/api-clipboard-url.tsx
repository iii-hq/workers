/**
 * `iii.clipboard.writeText` copies text; `iii.openUrl` opens an http, https or
 * mailto URL after the host asks the person, and resolves with whether it opened.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  IiiError,
  iii,
  Page,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

const COMMAND = 'pnpm --filter @iii-dev/native-ui-docs dev'

function Root() {
  const [result, setResult] = createSignal('Results show up here')
  const copy = async () => {
    try {
      await iii.clipboard.writeText(COMMAND)
      iii.ui.toast('Copied', 'success')
      setResult('clipboard.writeText → done')
    } catch (err) {
      setResult(`clipboard.writeText → ${err instanceof IiiError ? err.code : 'error'}: ${(err as Error).message}`)
    }
  }
  const open = async (url: string) => {
    try {
      const opened = await iii.openUrl(url)
      setResult(`openUrl(${url}) → ${opened}`)
    } catch (err) {
      setResult(`openUrl(${url}) → ${err instanceof IiiError ? err.code : 'error'}: ${(err as Error).message}`)
    }
  }
  return (
    <Page title="Clipboard and URLs">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={8}>
            <Text role="code">{COMMAND}</Text>
            <Button small kind="outline" icon="copy" onPress={() => void copy()}>
              Copy the command
            </Button>
          </Card>
          <Row gap={8} wrap>
            <Button icon="external-link" onPress={() => void open('https://iii.dev/components')}>
              https
            </Button>
            <Button icon="mail" kind="outline" onPress={() => void open('mailto:hello@example.com')}>
              mailto
            </Button>
            <Button kind="ghost" onPress={() => void open('file:///etc/hosts')}>
              file: (refused)
            </Button>
          </Row>
          <Text role="code">{result()}</Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
