/**
 * Progress is a thin bar: `value` 0..1 fills it, null makes it indeterminate
 * (it sweeps). `tone` colors the fill.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  onCleanup,
  Page,
  Progress,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

function Root() {
  const [value, setValue] = createSignal(0.35)
  const [upload, setUpload] = createSignal<number | null>(null)
  let timer: number | undefined
  const start = () => {
    clearInterval(timer)
    setUpload(0)
    timer = setInterval(() => {
      const next = Math.min(1, (upload() ?? 0) + 0.08)
      setUpload(next)
      if (next >= 1) clearInterval(timer)
    }, 250)
  }
  onCleanup(() => clearInterval(timer))
  return (
    <Page title="Progress">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            {`value={${value().toFixed(2)}}`}
          </Text>
          <Progress value={value()} />
          <Row gap={8}>
            <Button small kind="outline" onPress={() => setValue(Math.max(0, value() - 0.1))}>
              −10%
            </Button>
            <Button small kind="outline" onPress={() => setValue(Math.min(1, value() + 0.1))}>
              +10%
            </Button>
          </Row>
          <Text role="micro" tone="muted">
            value=null: indeterminate
          </Text>
          <Progress value={null} />
          <Text role="micro" tone="muted">
            tone
          </Text>
          <Progress value={0.9} tone="success" />
          <Progress value={0.6} tone="warning" />
          <Progress value={0.25} tone="danger" />
          <Text role="micro" tone="muted">
            An upload
          </Text>
          <Card gap={8}>
            <Row align="center" gap={8}>
              <Text weight={1}>native.js</Text>
              <Text role="small" tone="muted">
                {upload() === null ? 'Not started' : `${Math.round((upload() ?? 0) * 100)}%`}
              </Text>
            </Row>
            <Progress value={upload() ?? 0} tone={upload() === 1 ? 'success' : 'accent'} />
            <Button small icon="upload" onPress={start}>
              {upload() === null ? 'Upload' : 'Upload again'}
            </Button>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
