/**
 * The pieces around a message that is being written. They know little of the chat: names, words and what a press does
 * are given to them.
 */
import type {
  FieldKey,
  IconName,
  JSX,
  LookRun,
  MessageText,
  NodeRef,
  PickedFile,
  PickOptions,
  RefusedFile,
  TextRange,
} from '@iii-dev/native-ui'
import {
  Avatar,
  Band,
  Box,
  Button,
  Card,
  Chip,
  Column,
  createSignal,
  Divider,
  For,
  Icon,
  IconButton,
  Image,
  Index,
  iii,
  ListRow,
  Markdown,
  MessageField,
  Progress,
  Row,
  Scroll,
  Segmented,
  Show,
  Spacer,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import {
  type Asking,
  ready as canAsk,
  changed,
  colourOfOption,
  figureOf,
  MOST_OPTIONS,
  withoutOption,
} from '../../ui/src/ask'
import { type Choice, LISTS } from '../../ui/src/complete'
import type { Held, PersonRef, Thing } from './api'
import type { Attached } from './attached'
import { draws13 } from './drawn'
import { crossOf, figureOn, groundOf } from './face'
import { labelOf, type Mark } from './marks'
import { withNames } from './names'
import { Bot, dots, Face, isComputer, isWide, tall } from './parts'
import { emojiFile, fileIcon, largeOn, markdown, size, workerOf } from './rows'
import { me, people } from './state'

/** What looks out over the field where a place has a rule: who writes there, and what the rule is. Its foot is behind the field. */
export function Tray(props: { who: PersonRef; icon: IconName; rule: string }) {
  return (
    <Column padding={[0, 14]} width={-1}>
      <Card testTag="tray" padding={[8, 16, 40, 16]}>
        <Row gap={8} align="center">
          <Face of={props.who} size={20} />
          <Text role="small" tone="muted" weight={1} maxLines={1} text={props.who.display_name} />
          <Icon name={props.icon} size={14} tone="muted" />
          <Text role="small" tone="muted" text={props.rule} />
        </Row>
      </Card>
    </Column>
  )
}

const ICONS: Record<string, IconName> = {
  me: 'pencil',
  msg: 'message-circle',
  invite: 'user-plus',
  topic: 'hash',
  remind: 'clock',
  status: 'moon',
  pause: 'bell',
  mute: 'volume-x',
  leave: 'log-out',
}

/** A row of one line, and of two. As many show as leave the messages in sight; the half of one says there are more. */
const ONE = 48
/** Under a pointer. */
const NEAR = 40
const TWO = 56
const most = () => {
  const { height } = iii.env
  if (!draws13() || isComputer()) return height > 700 ? 312 : 216
  // It lies over the messages, between the page's head and the field: on a phone the keyboard takes of that, too.
  return height > 900 ? 312 : height > 800 ? 216 : 168
}

const Glyph = (props: { of: Choice }) => {
  const c = props.of
  if (c.person) return <Face of={c.person} size={24} />
  if (c.team) return <Image file={emojiFile(c.team)} width={20} height={20} fit="contain" a11yLabel={c.label} />
  if (c.emoji) return <Text size={18} text={c.emoji} />
  const icon = c.command ? (ICONS[c.key] ?? 'terminal') : c.tells === undefined ? 'hash' : 'users'
  return <Icon name={icon} size={16} tone="muted" />
}

/** What completes the word at the end, over the field and as wide as it. */
export function Offer(props: {
  mark: string
  choices: readonly Choice[]
  /** The one that the arrows are at. */
  picked: number
  onChoose: (choice: Choice) => void
}) {
  // Side by side on a phone, what is said of a command would leave no room for its name. Of a person it is short.
  const isNarrow = () => !isWide() && props.mark === '/'
  const row = () => (isNarrow() ? TWO : draws13() && isWide() ? NEAR : ONE)
  return (
    <Card
      testTag="choices"
      kind={draws13() ? 'raised' : 'card'}
      padding={draws13() ? [12, 0, 6, 0] : [10, 4, 4, 4]}
      gap={0}
    >
      <Text role="micro" tone="muted" padding={draws13() ? [0, 18, 6, 18] : [0, 10, 4, 10]} text={LISTS[props.mark]} />
      <Scroll height={Math.min(props.choices.length * row(), most())}>
        <For each={props.choices}>
          {(c, at) => (
            <ListRow
              testTag={`choice-${c.key}`}
              height={row()}
              compact
              selected={draws13() && at() === props.picked}
              padding={draws13() ? null : [0, 10]}
              title={c.label}
              subtitle={isNarrow() ? c.hint : ''}
              leading={<Glyph of={c} />}
              trailing={
                <Text testTag="hint" visible={!isNarrow()} role="small" tone="faint" maxLines={1} text={c.hint} />
              }
              onPress={() => props.onChoose(c)}
            />
          )}
        </For>
      </Scroll>
    </Card>
  )
}

/** Keeps the field so far down that a {@link Tray} is seen: a line as large as its words. */
export const UnderTray = () => <Text role="small" padding={[11, 0, 10, 0]} text={'\u00a0'} />

/** Something that goes with the message, in the field: what it is, how it stands, and the way to take it out. */
function Carried(props: {
  testTag: string
  outTag: string
  lead: JSX.Element
  title: string
  how: string
  /** How far it is, 0 to 1. Null: it is there. */
  part?: number | null
  isWrong?: boolean
  width: number
  onOut: () => void
}) {
  const on = () => typeof props.part === 'number'
  return (
    <Card
      testTag={props.testTag}
      // How far it is stands on the card's lower edge, so all are of one height.
      padding={[6, 4, on() ? 0 : 6, 6]}
      gap={4}
      selected
      width={props.width}
      tone={props.isWrong ? 'danger' : 'default'}
    >
      <Row gap={10} align="center">
        {props.lead}
        {/* In a `Scroll` a weight has nothing to share: what the picture and the button leave. */}
        <Column gap={0} width={props.width - 108}>
          <Text role="smallStrong" maxLines={1} overflow="middle" text={props.title} />
          <Text testTag="how" role="small" tone={props.isWrong ? 'danger' : 'faint'} maxLines={2} text={props.how} />
        </Column>
        <IconButton
          testTag={props.outTag}
          icon="x"
          label={`Take ${props.title} out`}
          size={32}
          tone="faint"
          onPress={props.onOut}
        />
      </Row>
      <Progress visible={on()} value={props.part ?? 0} />
    </Card>
  )
}

/** Two of them side by side, or on a phone one and the beginning of the next. `room`: how wide the field is inside. */
export const fileWidth = (room: number) => (room > 500 ? Math.floor((room - 8) / 2) : 224)

/** A file on its way into the message: how far it is, that it is there, or why it cannot go. */
export function Going(props: { of: Attached; width: number; onOut: () => void }) {
  const on = () => !props.of.error && !props.of.file
  const how = () => {
    const { error, part, size: bytes } = props.of
    // One from Storage comes by itself, and nobody says how far it is.
    if (on() && bytes === 0) return 'On its way'
    return error ?? (on() ? `${Math.round(part * 100)}% of ${size(bytes)}` : size(bytes))
  }
  return (
    <Carried
      testTag={`attached-${props.of.id}`}
      outTag={`take-out-${props.of.id}`}
      title={props.of.name}
      how={how()}
      part={on() ? props.of.part : null}
      isWrong={!!props.of.error}
      width={props.width}
      onOut={props.onOut}
      lead={
        <Show
          when={props.of.preview}
          fallback={
            <Avatar
              name=""
              shape="rounded"
              icon={props.of.error ? 'circle-alert' : fileIcon(props.of)}
              size={44}
              a11yLabel="File"
            />
          }
        >
          <Image src={props.of.preview ?? ''} width={44} height={44} radius={8} fit="cover" a11yLabel="Picture" />
        </Show>
      }
    />
  )
}

/** A card of another worker that goes with the message. */
export const GoingThing = (props: { of: Thing; at: number; width: number; onOut: () => void }) => (
  <Carried
    testTag={`carried-${props.at}`}
    outTag={`take-off-${props.at}`}
    title={props.of.title}
    how={dots(props.of.key || workerOf(props.of.kind).worker, props.of.state)}
    width={props.width}
    onOut={props.onOut}
    lead={
      <Avatar
        name=""
        shape="rounded"
        icon={workerOf(props.of.kind).icon}
        hue={workerOf(props.of.kind).hue}
        size={44}
        a11yLabel={workerOf(props.of.kind).worker}
      />
    }
  />
)

/**
 * The words: in the app's field for messages, where a mark, a name and a piece of code look as they will, Enter sends
 * and files are pasted; in an older app in a field of two lines, which has none of that.
 */
export const Words = (props: {
  testTag: string
  ref: (node: NodeRef) => void
  placeholder: string
  value: string | MessageText
  look: LookRun[]
  keys: FieldKey[] | null
  takesFiles: PickOptions | null
  /** Of an older app: the words alone. */
  onChange: (words: string) => void
  onType: (words: string, caret: TextRange) => void
  onKey: (key: FieldKey) => void
  onSubmit: () => void
  onFiles: (files: PickedFile[], refused: RefusedFile[]) => void
}) => (
  <Show
    when={draws13()}
    fallback={
      <TextField
        testTag={props.testTag}
        ref={props.ref}
        role="body"
        lines={2}
        placeholder={props.placeholder}
        value={typeof props.value === 'string' ? props.value : props.value.text}
        onChange={props.onChange}
      />
    }
  >
    <MessageField
      testTag={props.testTag}
      ref={props.ref}
      a11yLabel={props.placeholder}
      padding={[14, 18, 8, 18]}
      placeholder={props.placeholder}
      value={props.value}
      look={props.look}
      keys={props.keys}
      takesFiles={props.takesFiles}
      onChange={props.onType}
      onKey={props.onKey}
      onSubmit={props.onSubmit}
      onFiles={props.onFiles}
    />
  </Show>
)

/** One text to write in a card: a newer app draws the words alone, an older one puts a line under them. */
export const Line = (props: {
  testTag: string
  role: 'heading' | 'body'
  placeholder: string
  value: string
  onChange: (text: string) => void
  onSubmit?: () => void
}) => (
  <Show
    when={draws13()}
    fallback={
      <TextField
        testTag={props.testTag}
        weight={1}
        role={props.role}
        placeholder={props.placeholder}
        imeAction={props.onSubmit ? 'done' : 'default'}
        value={props.value}
        onChange={props.onChange}
        onSubmit={props.onSubmit}
      />
    }
  >
    <MessageField
      testTag={props.testTag}
      weight={1}
      maxLines={2}
      placeholder={props.placeholder}
      value={props.value}
      look={props.role === 'heading' && props.value ? [{ from: 0, to: props.value.length, as: 'strong' }] : []}
      onChange={(text) => props.onChange(text.replace(/\n/g, ' '))}
      onSubmit={() => props.onSubmit?.()}
    />
  </Show>
)

/** How wide and tall one of the marks is. */
const SIGN = 34
/** Those of a letter look as what they make. In the groups they stand in. */
const SIGNS: readonly (readonly { mark: Mark; letter?: string; icon?: IconName }[])[] = [
  [
    { mark: 'bold', letter: '**B**' },
    { mark: 'italic', letter: '*I*' },
    { mark: 'strike', letter: '~~S~~' },
    { mark: 'code', icon: 'code' },
  ],
  [
    { mark: 'list', icon: 'list' },
    { mark: 'quote', icon: 'message-square-quote' },
  ],
  [{ mark: 'link', icon: 'link' }],
]

/** The marks over the tools, with those that are on where one writes. */
export const Signs = (props: { on: ReadonlySet<Mark>; onMark: (mark: Mark) => void }) => (
  <>
    <For each={SIGNS}>
      {(group, at) => (
        <>
          <Show when={at() > 0}>
            <Box height={18} padding={[0, 6]} alignSelf="center">
              <Divider vertical />
            </Box>
          </Show>
          <For each={group}>
            {({ mark, letter, icon }) => (
              <Show
                when={letter}
                fallback={
                  <IconButton
                    testTag={`mark-${mark}`}
                    icon={icon ?? 'type'}
                    label={labelOf(mark)}
                    size={SIGN}
                    active={props.on.has(mark)}
                    onPress={() => props.onMark(mark)}
                  />
                }
              >
                <Card
                  testTag={`mark-${mark}`}
                  kind={props.on.has(mark) ? 'quiet' : 'plain'}
                  a11yLabel={labelOf(mark)}
                  width={SIGN}
                  height={SIGN}
                  padding={[6, 0]}
                  onPress={() => props.onMark(mark)}
                >
                  <Row justify="center">
                    <Markdown width={12} size={15} text={letter ?? ''} />
                  </Row>
                </Card>
              </Show>
            )}
          </For>
        </>
      )}
    </For>
  </>
)

/** Under the words when they name what there is to choose. */
export const MakeIt = (props: { options: readonly string[]; onPress: () => void }) => (
  <Card
    testTag="make-it"
    kind={draws13() ? 'quiet' : 'card'}
    selected={!draws13()}
    padding={[10, 12]}
    onPress={props.onPress}
  >
    <Row gap={10} align="center">
      <Icon name="wand-sparkles" size={14} />
      <Text role="strong" maxLines={1} text="Make it something they can press" />
      <Text role="small" tone="muted" weight={1} maxLines={1} text={props.options.join(', ')} />
      <Text visible={draws13() && isComputer()} role="codeSmall" tone="faint" text="Tab" />
    </Row>
  </Card>
)

/** The question that goes with the message, as it will be answered, and all that can be changed in it. */
export function AskCard(props: { of: Asking; room: number; onChange: (next: Asking) => void; onOut: () => void }) {
  const [words, setWords] = createSignal('')
  const say = (what: string) => {
    if (what.trim()) props.onChange(changed(props.of, what))
    setWords('')
  }
  const rename = (at: number, text: string) =>
    props.onChange({ ...props.of, options: props.of.options.map((o, i) => (i === at ? text.slice(0, 60) : o)) })
  const quick = () => {
    const { several, count, options } = props.of
    return [
      several ? '' : 'Several each',
      count ? '' : 'Ask how many',
      options.length < MOST_OPTIONS && !options.includes(NONE) ? `Add “${NONE}”` : '',
    ]
      .filter(Boolean)
      .slice(0, props.room > 500 ? 3 : 1)
  }
  const pictures = (option: string) => {
    const figure = figureOf(option)
    return figure ? figureOn(figure) : null
  }
  const isFull = () => props.of.options.length >= MOST_OPTIONS
  /** All of one width, with the place for one more. */
  const wide = () => {
    const many = props.of.options.length + (isFull() ? 0 : 1)
    return Math.floor((props.room - 22 - 6 * (many - 1)) / many)
  }
  const large = () => Math.min(48, wide() - 16)
  const isBig = () => wide() >= 100
  /** On a phone the cross is under the number, over the words and their line. */
  const high = () => (draws13() && !isBig() ? 148 : tall())
  const Worded = (option: () => string, at: number) => (
    <TextField
      testTag={`option-text-${at}`}
      role="smallStrong"
      placeholder="Answer"
      value={option()}
      onChange={(text) => rename(at, text)}
    />
  )
  /** An answer with all that it says on its colour, as it will be in the message. */
  const Filled = (option: () => string, at: number) => {
    const number = () => figureOf(option()) ?? ''
    const Out = () => (
      <IconButton
        testTag={`option-out-${at}`}
        visible={props.of.options.length > 2}
        icon="x"
        label={`Take ${option()} away`}
        size={28}
        onPress={() => props.onChange(withoutOption(props.of, at))}
      />
    )
    return (
      <Card flush>
        <Band fill={colourOfOption(option(), at)} height={high()} padding={[6, 4, 10, isBig() ? 12 : 7]}>
          <Row align="start">
            <Text size={largeOn(number(), wide())} fontWeight="semibold" weight={1} maxLines={1} text={number()} />
            <Show when={isBig()}>
              <Out />
            </Show>
          </Row>
          <Spacer weight={1} />
          <Show when={!isBig()}>
            <Row justify="end">
              <Out />
            </Row>
          </Show>
          <Column padding={[0, isBig() ? 8 : 3, 0, 0]}>{Worded(option, at)}</Column>
        </Band>
      </Card>
    )
  }
  return (
    <>
      <Card testTag="ask" padding={[8, 10, 10, 10]} gap={10}>
        <Row gap={6} align="center">
          <Line
            testTag="ask-question"
            role="heading"
            placeholder="What do you ask?"
            value={props.of.question}
            onChange={(question) => props.onChange({ ...props.of, question: question.slice(0, 300) })}
          />
          <IconButton testTag="ask-out" icon="x" label="Ask nothing" size={32} onPress={props.onOut} />
        </Row>
        <Row gap={6} align="start">
          <Index each={props.of.options}>
            {(option, at) => (
              <Column testTag={`option-${at}`} width={wide()} gap={2}>
                <Show when={!draws13()} fallback={Filled(option, at)}>
                  <Box>
                    <Image
                      src={groundOf(colourOfOption(option(), at), wide(), tall())}
                      width={-1}
                      height={tall()}
                      radius={10}
                      fit="cover"
                    />
                    <Column padding={[isBig() ? 8 : 4, 8]}>
                      <Image visible={!!pictures(option())} src={pictures(option())} width={large()} height={large()} />
                    </Column>
                    {/* Beside the number, or on a phone under it. */}
                    <Column width={-1} height={tall()} padding={4}>
                      <Spacer visible={!isBig()} weight={1} />
                      <Image
                        testTag={`option-out-${at}`}
                        visible={props.of.options.length > 2}
                        src={crossOf()}
                        width={28}
                        height={28}
                        alignSelf="end"
                        a11yLabel={`Take ${option()} away`}
                        onPress={() => props.onChange(withoutOption(props.of, at))}
                      />
                    </Column>
                  </Box>
                  {Worded(option, at)}
                </Show>
              </Column>
            )}
          </Index>
          <Show when={!isFull()}>
            <Card
              testTag="option-add"
              width={wide()}
              height={high()}
              a11yLabel="Add an answer"
              onPress={() => props.onChange({ ...props.of, options: [...props.of.options, ''] })}
            >
              <Spacer weight={1} />
              <Icon name="plus" size={18} tone="muted" alignSelf="center" />
              <Spacer weight={1} />
            </Card>
          </Show>
        </Row>
        <Row gap={8} align="center" wrap>
          <Segmented
            testTag="ask-several"
            compact
            options={['One each', 'Several']}
            selected={props.of.several ? 1 : 0}
            onSelect={(at) => props.onChange({ ...props.of, several: at === 1 })}
          />
          <Chip
            testTag="ask-count"
            icon="hash"
            text="How many"
            selected={props.of.count}
            onPress={() => props.onChange({ ...props.of, count: !props.of.count })}
          />
        </Row>
        <Text
          testTag="ask-needs"
          visible={!canAsk(props.of)}
          role="small"
          tone="muted"
          padding={[0, 4]}
          text={props.of.question.trim() ? 'Each answer needs words of its own.' : 'Write what you ask.'}
        />
      </Card>
      <Row gap={6} align="center">
        <TextField
          testTag="ask-say"
          weight={1}
          leadingIcon="pencil"
          placeholder="Say what to change"
          imeAction="done"
          value={words()}
          onChange={setWords}
          onSubmit={() => say(words())}
        />
        <For each={quick()}>
          {(one) => (
            <Button testTag={`ask ${one}`} small onPress={() => say(one.replace(/[“”]/g, ''))}>
              {one}
            </Button>
          )}
        </For>
      </Row>
    </>
  )
}
const NONE = 'None of these'

/** So many letters of what an agent wrote stand over the field whole. The rest is scrolled to. */
const SHORT = 400

/** What an agent wrote for the person, who sends it, changes it or drops it. */
export function HeldTray(props: {
  of: Held
  more: number
  onSend: () => void
  onChange: () => void
  onDrop: () => void
}) {
  const isLong = () => props.of.text.length > SHORT || props.of.text.split('\n').length > 8
  const Said = () => <Markdown testTag="held-text" text={markdown(withNames(props.of.text, people(), me()?.name))} />
  return (
    <Column padding={[0, isWide() ? 14 : 0]}>
      <Card testTag="held" selected padding={[14, 16]}>
        <Row gap={14} align="start">
          <Bot />
          <Column gap={6} weight={1}>
            <Row gap={5}>
              <Text testTag="held-by" role="smallStrong" maxLines={1} text={props.of.by} />
              <Text
                role="small"
                tone="muted"
                weight={1}
                maxLines={1}
                text={`wrote this for you${props.more > 0 ? `, and ${props.more} more` : ''}`}
              />
            </Row>
            <Show when={isLong()} fallback={<Said />}>
              <Scroll height={180}>
                <Said />
              </Scroll>
            </Show>
            <Row gap={6} wrap padding={[4, 0, 0, 0]}>
              <Button testTag="held-send" small kind="primary" onPress={props.onSend}>
                Send it
              </Button>
              <Button testTag="held-change" small onPress={props.onChange}>
                Change it
              </Button>
              <Button testTag="held-drop" small kind="ghost" onPress={props.onDrop}>
                Drop it
              </Button>
            </Row>
          </Column>
        </Row>
      </Card>
    </Column>
  )
}
