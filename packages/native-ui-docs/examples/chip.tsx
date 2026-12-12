/**
 * Chip is a compact choice or tag: `selected` for a filter that is on, a
 * `tone`, an `icon`, or a named `hue`. Press it to toggle.
 */
import {
  Chip,
  type ChipTone,
  Column,
  createSignal,
  defineApp,
  For,
  type Hue,
  Page,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

const FILTERS = ['Open', 'Mine', 'Review', 'Blocked']
const TONES: ChipTone[] = ['neutral', 'accent', 'success', 'warning', 'danger']
const HUES: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

function Root() {
  const [on, setOn] = createSignal<string[]>(['Open'])
  const toggle = (name: string) => setOn(on().includes(name) ? on().filter((n) => n !== name) : [...on(), name])
  const [agent, setAgent] = createSignal<Hue>('purple')
  return (
    <Page title="Chip">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Filters: selected
          </Text>
          <Row gap={6} wrap>
            <For each={FILTERS}>
              {(name) => (
                <Chip selected={on().includes(name)} icon="funnel" onPress={() => toggle(name)}>
                  {name}
                </Chip>
              )}
            </For>
          </Row>
          <Text role="small" tone="muted">
            {on().length ? `Filtering by ${on().join(', ')}` : 'No filter'}
          </Text>
          <Text role="micro" tone="muted">
            tone
          </Text>
          <Row gap={6} wrap>
            <For each={TONES}>{(tone) => <Chip tone={tone}>{tone}</Chip>}</For>
            <Chip enabled={false}>disabled</Chip>
          </Row>
          <Text role="micro" tone="muted">
            hue (catalogue 2): pick an agent color
          </Text>
          <Row gap={6} wrap>
            <For each={HUES}>
              {(hue) => (
                <Chip hue={hue} selected={agent() === hue} icon="bot" onPress={() => setAgent(hue)}>
                  {hue}
                </Chip>
              )}
            </For>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
