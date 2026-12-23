/** Catalogue 6, what the person does: a button held, a page's keys, pictures that stop one by one. */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  type HoldPhase,
  IconButton,
  Page,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

function Root() {
  const [at, setAt] = createSignal(1)
  const [held, setHeld] = createSignal<HoldPhase | 'pressed'>()
  const [last, setLast] = createSignal('')
  return (
    <Page
      title="Gestures"
      shortcuts={[
        { id: 'next', keys: 'j', label: 'Next picture' },
        { id: 'send', keys: 'mod+enter', label: 'Send' },
        { id: 'never', keys: 'hyper+j', label: 'Not keys of the catalogue' },
      ]}
      onShortcut={(id) => {
        setLast(id)
        if (id === 'next') setAt((i) => i + 1)
      }}
    >
      <Column gap={16}>
        <Button testTag="talk" icon="mic" text="Talk" onPress={() => setHeld('pressed')} onHold={setHeld} />
        <IconButton testTag="talk-icon" icon="mic" label="Talk" onHold={setHeld} />
        <Scroll testTag="pictures" axis="horizontal" snap="center" gap={12} at={at()} onSelect={setAt}>
          {['Before', 'After', 'In stock', 'Payment'].map((name) => (
            <Card width={220} height={140}>
              <Text>{name}</Text>
            </Card>
          ))}
        </Scroll>
        <Text testTag="said">{`${held() ?? 'none'}, ${last() || 'none'}, ${at()}`}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
