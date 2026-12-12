/**
 * Icon draws a Lucide icon from the catalogue's set (`name`) at a `size`, in a
 * `tone` or a named `hue`. A name outside the set draws a neutral square.
 */
import { Column, defineApp, For, type Hue, Icon, Page, Row, Scroll, Text, type Tone } from '@iii-dev/native-ui'

const NAMES = [
  'house',
  'search',
  'bell',
  'settings',
  'terminal',
  'git-branch',
  'bot',
  'sparkles',
  'database',
  'cloud',
  'rocket',
  'bug',
] as const
const TONES: Tone[] = ['default', 'secondary', 'muted', 'success', 'warning', 'danger', 'accent', 'attention']
const HUES: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

function Root() {
  return (
    <Page title="Icon">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            name
          </Text>
          <Row gap={14} wrap>
            <For each={NAMES}>{(name) => <Icon name={name} />}</For>
          </Row>
          <Text role="micro" tone="muted">
            size: 12, 16 (default), 20, 24, 32
          </Text>
          <Row gap={14} align="center">
            <For each={[12, 16, 20, 24, 32]}>{(size) => <Icon name="zap" size={size} />}</For>
          </Row>
          <Text role="micro" tone="muted">
            tone
          </Text>
          <Column gap={6}>
            <For each={TONES}>
              {(tone) => (
                <Row gap={8} align="center">
                  <Icon name="circle-check" tone={tone} />
                  <Text tone="secondary">{tone}</Text>
                </Row>
              )}
            </For>
          </Column>
          <Text role="micro" tone="muted">
            hue (catalogue 2): the app's agent and project colors
          </Text>
          <Row gap={14}>
            <For each={HUES}>{(hue) => <Icon name="folder" size={20} hue={hue} />}</For>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
