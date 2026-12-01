/**
 * Avatar shows a person or an agent: the initials of `name` in a color picked
 * from it (the same on every host), an `image` (a data URI) or an `icon`, and a `status` dot.
 */
import {
  Avatar,
  Card,
  Column,
  createSignal,
  type DotTone,
  defineApp,
  For,
  Page,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

/** A 24 × 24 PNG made for this page (156 bytes). */
const FACE =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABgAAAAYCAIAAABvFaqvAAAAY0lEQVR42mP4Yh9HFcQwahAVDPr77NLfZ5coMghiBDIixyBMU/CbRWODcJmCxywaGzT4woia0U/NBDnI8lp3zDesiASDcBmB3zgGUo3AZRwD2aagmcVAiSnIZlHVIEpMgZsFALdF9m7PICXKAAAAAElFTkSuQmCC'

const PEOPLE: [string, DotTone][] = [
  ['Ada Lovelace', 'ok'],
  ['Grace Hopper', 'warn'],
  ['Alan Turing', 'alert'],
  ['Linus', 'ink'],
]

function Root() {
  const [picked, setPicked] = createSignal('Tap an avatar')
  return (
    <Page title="Avatar">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Initials from the name, a color from the name
          </Text>
          <Row gap={10} align="center">
            <For each={PEOPLE}>{([name]) => <Avatar name={name} size={40} onPress={() => setPicked(name)} />}</For>
          </Row>
          <Text role="micro" tone="muted">
            image, icon and hue, shape="rounded", empty
          </Text>
          <Row gap={10} align="center">
            <Avatar name="Photo" image={FACE} size={40} onPress={() => setPicked('Photo')} />
            <Avatar name="Claude" icon="bot" hue="purple" size={40} onPress={() => setPicked('Claude')} />
            <Avatar name="Codex" icon="square-terminal" hue="green" shape="rounded" size={40} />
            <Avatar name="CI" icon="rocket" hue="amber" shape="rounded" size={40} />
            <Avatar size={40} />
          </Row>
          <Text role="micro" tone="muted">
            size 20 to 56, status
          </Text>
          <Row gap={12} align="center">
            <Avatar name="Ada Lovelace" size={20} />
            <Avatar name="Grace Hopper" size={32} status="ok" />
            <Avatar name="Linus" size={44} status="warn" />
            <Avatar name="Alan Turing" size={56} status="alert" />
          </Row>
          <Text role="micro" tone="muted">
            In a row of people
          </Text>
          <Card gap={10}>
            <For each={PEOPLE}>
              {([name, status]) => (
                <Row gap={10} align="center">
                  <Avatar name={name} size={28} status={status} />
                  <Text weight={1}>{name}</Text>
                  <Text role="small" tone="muted">
                    {status}
                  </Text>
                </Row>
              )}
            </For>
          </Card>
          <Text role="small" tone="muted">
            {picked()}
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
