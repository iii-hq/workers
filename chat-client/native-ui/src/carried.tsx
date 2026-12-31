/**
 * What a message carries besides its words: a question that is answered by pressing, cards of other workers, and what
 * somebody said aloud. They are drawn in the rows of a List, so each has all its places, and shows those it needs.
 */
import {
  Avatar,
  type Bound,
  Box,
  Button,
  Card,
  Chart,
  Column,
  Icon,
  Image,
  Meter,
  type Prop,
  Row,
  Spacer,
  Steps,
  Text,
  Waveform,
} from '@iii-dev/native-ui'
import { isWide } from './parts'
import type { Asked, Choice, Row as MessageRow, Shown, Spoken } from './rows'

type Press = (row: MessageRow) => void

/** How tall the colour of a choice is, with its number and those who chose it on it. */
export const tall = () => (isWide() ? 112 : 100)

/** One to press: its colour with the number on it, and under it what it says and who chose it. */
const Tile = (p: { of: Bound<Choice>; size: Prop<number>; at: number; onPress: Press; onLongPress: Press }) => (
  <Column visible={p.of.on} weight={1} gap={4}>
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
        <Column width={-1} height={tall()} gap={0} padding={[0, 6, 8, 6]}>
          <Image visible={p.of.hasFigure} src={p.of.figure} width={p.size} height={p.size} />
          <Spacer weight={1} />
          <Image visible={p.of.hasCrew} src={p.of.crew} width={48} height={36} alignSelf="end" />
        </Column>
      </Box>
      <Row gap={4} padding={[0, 6]}>
        <Text role="smallStrong" weight={1} maxLines={3} text={p.of.text} />
        <Text visible={p.of.hasTotal} role="codeSmall" text={p.of.total} />
      </Row>
    </Card>
    <Text role="small" tone="muted" maxLines={2} padding={[0, 4]} text={p.of.who} />
  </Column>
)

/** A question, as the person answers it. */
export const Question = (p: {
  of: Bound<Asked>
  width: number | null
  onAnswer: (row: MessageRow, at: number) => void
  onLongPress: Press
}) => {
  const One = (t: { of: Bound<Choice>; at: number }) => (
    <Tile of={t.of} at={t.at} size={p.of.size} onPress={(row) => p.onAnswer(row, t.at)} onLongPress={p.onLongPress} />
  )
  return (
    <Card testTag="question" visible={p.of.on} width={p.width} padding={[13, 11, 12, 11]} gap={10}>
      <Text role="heading" padding={[0, 4]} text={p.of.question} />
      <Row gap={6} align="start">
        <One of={p.of.choice0} at={0} />
        <One of={p.of.choice1} at={1} />
        <One of={p.of.choice2} at={2} />
        <One of={p.of.choice3} at={3} />
        <One of={p.of.choice4} at={4} />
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
