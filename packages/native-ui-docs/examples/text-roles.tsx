/**
 * Every Text role and every tone, as the app draws them. Roles are the app's
 * type styles; tones are its text colors (attention is the color of a question waiting).
 */
import { Column, Divider, defineApp, For, Page, Row, Scroll, Text, type TextRole, type Tone } from '@iii-dev/native-ui'

const ROLES: TextRole[] = [
  'display',
  'title',
  'heading',
  'large',
  'body',
  'strong',
  'small',
  'smallStrong',
  'micro',
  'code',
  'codeSmall',
  'id',
  'idSmall',
]

const TONES: Tone[] = [
  'default',
  'secondary',
  'muted',
  'faint',
  'dim',
  'success',
  'warning',
  'danger',
  'accent',
  'attention',
]

function Root() {
  return (
    <Page title="Text roles and tones">
      <Scroll weight={1}>
        <Column gap={10} padding={16}>
          <For each={ROLES}>
            {(role) => (
              <Row gap={12} align="center">
                <Text role="idSmall" tone="muted" width={88}>
                  {role}
                </Text>
                <Text role={role} weight={1} maxLines={1}>
                  The quick brown fox
                </Text>
              </Row>
            )}
          </For>
          <Divider />
          <For each={TONES}>
            {(tone) => (
              <Row gap={12} align="center">
                <Text role="idSmall" tone="muted" width={88}>
                  {tone}
                </Text>
                <Text tone={tone} weight={1}>
                  Seven runs passed, one is waiting
                </Text>
              </Row>
            )}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
