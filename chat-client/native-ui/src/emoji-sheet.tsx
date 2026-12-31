/** The emoji to choose from: the ones people reach for, the team's own, and all the others by group or by name. */
import {
  Button,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  For,
  Image,
  List,
  Row,
  Scroll,
  Sheet,
  Show,
  Spinner,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { type Emoji, FEW, findEmoji, findTeamEmoji } from '../../ui/src/emoji'
import { askEmoji, known, standing } from './emoji'
import { emojiFile } from './rows'
import { emoji } from './writing'

const EMOJI = ['👍', '❤️', '😂', '🎉', '👀', '✅', '🙏', '🔥', '💯', '😮', '😢', '👎']
/** So many are shown of what was found: whoever wants another one writes more. */
const FOUND = 80
const EIGHT = [0, 1, 2, 3, 4, 5, 6, 7]

/** Eight in a line. A row is drawn from a template, which has no loop: each has its place in it. */
type Line = { key: string } & Record<`e${number}`, string>
const linesOf = (name: string, all: readonly Emoji[]): Line[] =>
  all.flatMap((_, at) =>
    at % 8
      ? []
      : [{ key: `${name} ${at / 8}`, ...Object.fromEntries(EIGHT.map((i) => [`e${i}`, all[at + i]?.emoji ?? ''])) }],
  )

/**
 * What stands in a Sheet to choose one. A List is drawn whole there, and not only what is on the screen: so it is one
 * group at a time.
 */
export function EmojiChoice(props: {
  /** Of each emoji: `react` for `react-👍`. */
  each: string
  /** Those that are chosen already. */
  isOn?: (emoji: string) => boolean
  /** As it is written: one of the team's is `:name:`. */
  onPick: (emoji: string) => void
}) {
  const [query, setQuery] = createSignal('')
  const [group, setGroup] = createSignal('')
  void askEmoji()
  const words = () => query().trim()
  const team = () => (words() ? findTeamEmoji(emoji(), words()) : emoji())
  const found = createMemo(() => (words() ? findEmoji(words(), known()) : []))
  /** Those used often stand over them already. */
  const groups = () => (known() === FEW ? FEW.groups : known().groups.slice(1))
  const list = createList<Line>({ key: 'key' })
  createEffect(() => {
    const of = groups().find((g) => g.name === group()) ?? groups()[0]
    list.set(words() ? linesOf('found', found().slice(0, FOUND)) : of ? linesOf(of.name, of.emoji) : [])
  })
  return (
    <Column gap={12} padding={[0, 0, 16, 0]}>
      <TextField
        testTag="find-emoji"
        clearable
        leadingIcon="search"
        autocorrect={false}
        placeholder="Search emoji"
        value={query()}
        onChange={setQuery}
      />
      <Show when={!words()}>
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
      </Show>
      <Show when={team().length > 0}>
        <Column gap={8}>
          <Text role="micro" tone="muted">
            Team
          </Text>
          <Row wrap gap={12}>
            <For each={team()}>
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
      <Show when={!words() && standing() === 'all'}>
        <Scroll axis="horizontal" gap={8}>
          <For each={groups()}>
            {({ name }) => (
              <Chip
                testTag={`group-${name}`}
                text={name}
                selected={name === (group() || groups()[0].name)}
                onPress={() => setGroup(name)}
              />
            )}
          </For>
        </Scroll>
      </Show>
      <Spinner visible={standing() === 'asked'} padding={8} />
      <Show when={standing() === 'missing'}>
        <Row gap={8} align="center">
          <Text testTag="emoji-missing" role="small" tone="muted" weight={1}>
            The other emoji cannot be read now.
          </Text>
          <Button testTag="emoji-again" small onPress={() => void askEmoji()}>
            Try again
          </Button>
        </Row>
      </Show>
      <List
        testTag="all-emoji"
        visible={standing() !== 'asked'}
        source={list}
        templates={[
          (row) => (
            <Row>
              {EIGHT.map((i) => (
                <Text
                  testTag={`at-${i}`}
                  weight={1}
                  size={26}
                  align="center"
                  padding={[8, 0]}
                  text={row[`e${i}`]}
                  onPress={(line: Line) => line[`e${i}`] && props.onPick(line[`e${i}`])}
                />
              ))}
            </Row>
          ),
        ]}
      />
      <Text
        testTag="no-emoji"
        visible={!!words() && team().length === 0 && found().length === 0}
        role="small"
        tone="muted"
        text={`No emoji for “${words()}”`}
      />
    </Column>
  )
}

export function EmojiSheet(props: {
  testTag: string
  each: string
  title: string
  open: boolean
  isOn?: (emoji: string) => boolean
  onPick: (emoji: string) => void
  onDismiss: () => void
}) {
  return (
    <Sheet testTag={props.testTag} open={props.open} title={props.title} onDismiss={props.onDismiss}>
      <Show when={props.open}>
        <EmojiChoice each={props.each} isOn={props.isOn} onPick={props.onPick} />
      </Show>
    </Sheet>
  )
}
