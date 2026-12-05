/**
 * Sheet slides up over the page while `open` is true: a `title` and its
 * content. A swipe down or a tap outside is `onDismiss`; set `open` false then.
 */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  Page,
  Row,
  Segmented,
  Sheet,
  Text,
  TextField,
} from '@iii-dev/native-ui'

const PRIORITIES = ['Low', 'Normal', 'High']

function Root() {
  const [open, setOpen] = createSignal(false)
  const [title, setTitle] = createSignal('')
  const [priority, setPriority] = createSignal(1)
  const [saved, setSaved] = createSignal<string[]>([])
  const save = () => {
    setSaved([...saved(), `${title() || 'Untitled'} (${PRIORITIES[priority()]})`])
    setTitle('')
    setOpen(false)
  }
  return (
    <Page title="Sheet">
      <Column gap={12} padding={16}>
        <Button kind="primary" icon="plus" onPress={() => setOpen(true)}>
          New ticket
        </Button>
        <Text role="small" tone="muted">
          {saved().length ? `Saved: ${saved().join(', ')}` : 'Nothing saved yet'}
        </Text>
      </Column>
      <Sheet open={open()} title="New ticket" onDismiss={() => setOpen(false)}>
        <Column gap={12} padding={16}>
          <TextField
            label="Title"
            placeholder="What needs doing?"
            value={title()}
            onChange={setTitle}
            onSubmit={save}
          />
          <Segmented options={PRIORITIES} selected={priority()} onSelect={setPriority} />
          <Row gap={8} justify="end">
            <Button kind="ghost" onPress={() => setOpen(false)}>
              Cancel
            </Button>
            <Button kind="primary" onPress={save}>
              Save
            </Button>
          </Row>
        </Column>
      </Sheet>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
