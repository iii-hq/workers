/**
 * What a message carries besides its words: a question that is answered by pressing, cards of other workers, and what
 * somebody said aloud. They are drawn in the rows of a List, so each has all its places, and shows those it needs.
 */
import {
  Avatar,
  Band,
  type Bound,
  Box,
  Button,
  Card,
  Chart,
  Column,
  Icon,
  Image,
  Meter,
  Row,
  Steps,
  Text,
  Waveform,
} from '@iii-dev/native-ui'
import { draws13 } from './drawn'
import { isWide, tall } from './parts'
import type { Asked, Choice, Row as MessageRow, Shown, Spoken } from './rows'

type Press = (row: MessageRow) => void

/** One to press: all that it says on its colour, and under it who chose it. */
const One = (p: { of: Bound<Choice>; all: Bound<Asked>; onPress: Press; onLongPress: Press; at: number }) => (
  <Column visible={p.of.on} width={p.all.wide} gap={6}>
    <Card
      testTag={`choice-${p.at}`}
      flush
      tone={p.of.mine}
      a11yLabel={p.of.label}
      onPress={p.onPress}
      onLongPress={p.onLongPress}
    >
      {/* In the row of a List a share of the room is none, so what stands at the foot is spread from the top. */}
      <Band fill={p.of.fill} height={tall()} padding={[10, 10, 12, 12]} justify="spaceBetween">
        <Text visible={p.of.hasFigure} size={p.of.large} fontWeight="semibold" maxLines={1} text={p.of.number} />
        <Text visible={p.of.isWords} role="heading" fontWeight="semibold" maxLines={3} text={p.of.text} />
        <Column>
          <Image
            visible={p.of.hasCrew}
            src={p.of.crew}
            width={isWide() ? 48 : 40}
            height={isWide() ? 36 : 30}
            alignSelf="end"
          />
          <Text visible={p.of.hasFigure} role="strong" fontWeight="semibold" maxLines={2} text={p.of.text} />
        </Column>
      </Band>
    </Card>
    <Text role="small" tone="muted" maxLines={2} padding={[0, 2]} text={p.of.who} />
  </Column>
)

/** In an older app its colour is a picture with the number on it, and what it says stands under that. */
const Old = (p: { of: Bound<Choice>; all: Bound<Asked>; onPress: Press; onLongPress: Press; at: number }) => (
  <Column visible={p.of.on} width={p.all.wide} gap={4}>
    <Card
      testTag={`choice-${p.at}`}
      padding={[3, 3, 8, 3]}
      gap={6}
      tone={p.of.mine}
      a11yLabel={p.of.label}
      onPress={p.onPress}
      onLongPress={p.onLongPress}
    >
      <Box>
        <Image src={p.of.ground} width={-1} height={tall()} radius={9} fit="cover" />
        <Column padding={6}>
          <Image visible={p.of.hasFigure} src={p.of.figure} width={p.all.size} height={p.all.size} />
        </Column>
        <Column width={-1} padding={[tall() - 44, 6, 0, 0]}>
          <Image visible={p.of.hasCrew} src={p.of.crew} width={48} height={36} alignSelf="end" />
        </Column>
      </Box>
      <Text role="smallStrong" maxLines={3} padding={[0, 5]} text={p.of.text} />
    </Card>
    <Text role="small" tone="muted" maxLines={2} padding={[0, 4]} text={p.of.who} />
  </Column>
)

/** A question, as the person answers it. */
export const Question = (p: {
  of: Bound<Asked>
  onAnswer: (row: MessageRow, at: number) => void
  onLongPress: Press
}) => {
  const Choice = draws13() ? One : Old
  const Tile = (t: { of: Bound<Choice>; at: number }) => (
    <Choice of={t.of} all={p.of} at={t.at} onPress={(row) => p.onAnswer(row, t.at)} onLongPress={p.onLongPress} />
  )
  return (
    <Card testTag="question" visible={p.of.on} width={p.of.room} padding={[13, 11, 12, 11]} gap={10}>
      <Text role="heading" fontWeight="semibold" padding={[0, 4]} text={p.of.question} />
      <Row gap={6} align="start" wrap>
        <Tile of={p.of.choice0} at={0} />
        <Tile of={p.of.choice1} at={1} />
        <Tile of={p.of.choice2} at={2} />
        <Tile of={p.of.choice3} at={3} />
        <Tile of={p.of.choice4} at={4} />
      </Row>
      <Text testTag="standing" role="smallStrong" padding={[0, 4]} text={p.of.foot} />
    </Card>
  )
}

/** A ticket with its columns, a pull request with its checks, rows as bars, or a quiet card of a kind nobody knows. */
export const ThingCard = (p: {
  of: Bound<Shown>
  at: number
  width: number | null
  onPress: Press
  onLongPress: Press
}) => (
  <Card
    testTag={`thing-${p.at}`}
    visible={p.of.on}
    width={p.width}
    padding={[10, 14, 12, 12]}
    gap={8}
    onPress={p.onPress}
    onLongPress={p.onLongPress}
  >
    <Row gap={9} align="center">
      <Avatar name="" shape="rounded" icon={p.of.icon} hue={p.of.hue} size={24} />
      <Text role="smallStrong" weight={1} maxLines={1} text={p.of.worker} />
      <Text visible={p.of.hasState} role="smallStrong" tone={p.of.stateTone} maxLines={1} text={p.of.state} />
      <Text role="codeSmall" tone="muted" maxLines={1} text={p.of.key} />
      <Icon visible={p.of.opens} name="external-link" size={14} tone="faint" />
    </Row>
    <Text role="strong" maxLines={3} text={p.of.title} />
    <Steps visible={p.of.hasLanes} axis="horizontal" compact items={p.of.lanes} />
    <Meter
      visible={p.of.hasChecks}
      values={p.of.checks}
      tones={p.of.checkTones}
      labels={p.of.checkNames}
      thickness={6}
    />
    <Chart visible={p.of.hasBars} kind="bar" height={120} series={p.of.bars} labels={p.of.barNames} hues={ROWS} axes />
    <Text visible={p.of.hasText} role="small" tone="muted" maxLines={6} text={p.of.text} />
  </Card>
)
const ROWS = ['rose'] as const

/** What somebody said: how it sounds, how long it is, and the words when somebody wrote them down. */
export const VoiceLine = (p: { of: Bound<Spoken>; width: number | null; onPlay: Press; onLongPress: Press }) => (
  <Column visible={p.of.on} gap={6} width={p.width}>
    <Row gap={12} align="center">
      <Button testTag="play" small kind="primary" icon="play" a11yLabel="Play" onPress={p.onPlay} />
      <Waveform weight={1} height={32} peaks={p.of.peaks} a11yLabel="Voice message" />
      <Text role="codeSmall" tone="muted" text={p.of.length} />
    </Row>
    <Text
      testTag="spoken"
      visible={p.of.hasWords}
      tone="secondary"
      selectable
      text={p.of.words}
      onLongPress={p.onLongPress}
    />
  </Column>
)
