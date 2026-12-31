/** The emoji to choose from: the ones people reach for, then the team's own. */
import { Button, Column, For, Image, Row, Sheet, Show, Text } from '@iii-dev/native-ui'
import { emojiFile } from './rows'
import { emoji } from './writing'

const EMOJI = ['👍', '❤️', '😂', '🎉', '👀', '✅', '🙏', '🔥', '💯', '😮', '😢', '👎']

export function EmojiSheet(props: {
  testTag: string
  /** Of each emoji: `react` for `react-👍`. */
  each: string
  title: string
  open: boolean
  /** Those that are chosen already. */
  isOn?: (emoji: string) => boolean
  /** As it is written: one of the team's is `:name:`. */
  onPick: (emoji: string) => void
  onDismiss: () => void
}) {
  return (
    <Sheet testTag={props.testTag} open={props.open} title={props.title} onDismiss={props.onDismiss}>
      <Column gap={0} padding={[4, 0, 16, 0]}>
        <Row wrap gap={8}>
          <For each={EMOJI}>
            {(one) => (
              <Button
                testTag={`${props.each}-${one}`}
                kind={props.isOn?.(one) ? 'primary' : 'secondary'}
                onPress={() => props.onPick(one)}
              >
                {one}
              </Button>
            )}
          </For>
        </Row>
        <Show when={emoji().length > 0}>
          <Column gap={0}>
            <Text role="micro" tone="muted" padding={[18, 0, 8, 0]}>
              Team
            </Text>
            <Row wrap gap={12}>
              <For each={emoji()}>
                {(one) => (
                  <Column gap={4} align="center" width={72}>
                    <Image
                      testTag={`${props.each}-:${one.name}:`}
                      file={emojiFile(one)}
                      width={32}
                      height={32}
                      fit="contain"
                      a11yLabel={`:${one.name}:`}
                      onPress={() => props.onPick(`:${one.name}:`)}
                    />
                    <Text role="small" tone="muted" maxLines={1} text={`:${one.name}:`} />
                  </Column>
                )}
              </For>
            </Row>
          </Column>
        </Show>
      </Column>
    </Sheet>
  )
}
