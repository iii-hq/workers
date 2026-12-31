/** A cover for each bucket, the one with the newest file first, and "Another bucket" last. */
import {
  Band,
  Box,
  Card,
  Column,
  createMemo,
  For,
  Icon,
  type IconName,
  Image,
  iii,
  type JSX,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { bucketMenu } from '../actions'
import { type Bucket, type Latest, type LatestBucket, picture } from '../api'
import { drawable, endingOf, nameOf } from '../kinds'
import { buckets, readBuckets } from '../latest'
import { covers, inside, type Piece } from '../layout'
import { type Nest, nest } from '../nest'
import { problemOf } from '../problem'
import { gap, isWide, tall } from '../ui'
import { countOf } from '../words'
import { openBucket } from './wall'

interface Cover {
  name: string
  known: LatestBucket | undefined
  bucket: Bucket | undefined
  files: Latest[]
}

/** The buckets by their newest file; what has none, or couldn't be read, after them by name. */
export function coversOf(all: readonly Bucket[], known: readonly LatestBucket[], files: readonly Latest[]): Cover[] {
  const at = (c: Cover) => (c.known?.latest_at ? Date.parse(c.known.latest_at) : 0)
  return all
    .map((bucket) => ({
      name: bucket.name,
      bucket,
      known: known.find((k) => k.bucket === bucket.name),
      files: files.filter((f) => f.bucket === bucket.name),
    }))
    .sort((a, b) => at(b) - at(a) || (a.name < b.name ? -1 : 1))
}

/** What Row and Column make of a layout; `across` and `high` are the whole's, in dp. */
function Nested(props: {
  of: Nest
  /** Its share of the row it is in. In a column a part has its own height: the pieces give it. */
  share?: number
  gap: number
  draw(piece: number): JSX.Element
}): JSX.Element {
  const of = props.of
  const share = props.share === undefined ? { width: -1 } : { weight: props.share, width: 0 }
  if ('piece' in of) return <Column {...share}>{props.draw(of.piece)}</Column>
  return of.across ? (
    <Row {...share} gap={props.gap} align="start">
      {of.parts.map((p) => (
        <Nested of={p.of} share={p.share} gap={props.gap} draw={props.draw} />
      ))}
    </Row>
  ) : (
    <Column {...share} gap={props.gap}>
      {of.parts.map((p) => (
        <Nested of={p.of} gap={props.gap} draw={props.draw} />
      ))}
    </Column>
  )
}

function Face(props: { file: Latest; height: number }) {
  const f = props.file
  return drawable(f.key) ? (
    <Image file={picture(f, 640)} fit="cover" width={-1} height={props.height} />
  ) : (
    <Column height={props.height} width={-1} padding={10}>
      <Text role="strong" tone="muted">
        {endingOf(nameOf(f.key)).toUpperCase() || 'FILE'}
      </Text>
    </Column>
  )
}

/** The files inside a cover: rows by hand, because each picture needs a height and only the script knows it. */
function Files(props: { files: readonly Latest[]; cover: Piece; height: number }) {
  const pieces = () => inside(props.files.length, props.cover, isWide())
  const draw = (tree: Nest) => (
    <Nested
      of={tree}
      gap={2}
      draw={(i) => <Face file={props.files[i]} height={Math.floor((props.height * pieces()[i][3]) / 1000) - 1} />}
    />
  )
  return <Show when={pieces().length > 0}>{draw(nest(pieces()))}</Show>
}

function CoverView(props: { of: Cover; piece: Piece; onChanged(): void }) {
  const c = () => props.of
  const height = () => tall(props.piece[3])
  const failed = () => {
    const error = c().known?.error
    const b = c().bucket
    if (error && c().known?.state === 'failed') return problemOf(error, c().name).title
    return b?.error
      ? problemOf({ code: 'BUCKET_UNAVAILABLE', message: b.error, stage: b.error_stage }, c().name).title
      : null
  }
  const files = () => c().known?.files ?? 0
  const all = () => c().known?.all !== false
  return (
    <Box height={height()} width={-1}>
      <Show
        when={!failed() && c().files.length > 0}
        fallback={
          <Column height={height()} width={-1} align="center" justify="center">
            <Icon name={(c().bucket?.display?.icon ?? 'hard-drive') as IconName} size={28} />
          </Column>
        }
      >
        <Files files={c().files} cover={props.piece} height={height()} />
      </Show>
      <Column height={height()} width={-1} justify="end">
        <Band padding={[10, 12, 10, 12]} gap={2}>
          <Text role="strong" maxLines={1} overflow="middle">
            {c().name}
          </Text>
          <Show
            when={!failed()}
            fallback={
              <Text role="small" maxLines={2}>
                {failed() ?? ''}
              </Text>
            }
          >
            <Row gap={6}>
              <Text role="small" maxLines={1}>
                {c().known?.state === 'reading' && !c().known?.files
                  ? 'Reading…'
                  : files()
                    ? countOf(files(), all())
                    : 'No files yet'}
              </Text>
              <Show when={c().known?.latest_at}>
                {(at) => <Timestamp role="small" at={Date.parse(at())} style="relative" />}
              </Show>
            </Row>
          </Show>
        </Band>
      </Column>
      <Text
        testTag={`cover-${c().name}`}
        text=" "
        height={height()}
        width={-1}
        a11yLabel={`${c().name}, ${failed() ?? countOf(files(), all())}`}
        onPress={() => openBucket(c().name)}
        onLongPress={() => void bucketMenu(null, c().name, props.onChanged)}
      />
    </Box>
  )
}

export function CoversView(props: { files: readonly Latest[]; known: readonly LatestBucket[]; onAgain(): void }) {
  const list = createMemo(() => coversOf(buckets() ?? [], props.known, props.files))
  const pieces = createMemo(() => covers(list().length, isWide()))
  const changed = () => {
    void readBuckets()
    props.onAgain()
  }
  const another = () => void iii.nav.push('editor', {}).then(changed)
  /** Another number of buckets, or another width, is another tree: Row and Column can't move a piece. */
  const tree = createMemo(() => ({ of: nest(pieces()), wide: isWide() }))
  return (
    <Scroll weight={1} testTag="covers" onRefresh={props.onAgain}>
      <For each={[tree()]}>
        {(t) => (
          <Nested
            of={t.of}
            gap={gap()}
            draw={(i) => (
              <Show
                when={list()[i]}
                fallback={
                  <Card
                    testTag="another"
                    height={tall(pieces()[i][3])}
                    a11yLabel="Another bucket"
                    onPress={another}
                    padding={12}
                  >
                    <Column height={tall(pieces()[i][3]) - 26} width={-1} align="center" justify="center" gap={8}>
                      <Icon name="plus" size={22} />
                      <Text role="small" align="center">
                        Another bucket
                      </Text>
                    </Column>
                  </Card>
                }
              >
                {(c) => <CoverView of={c()} piece={pieces()[i]} onChanged={changed} />}
              </Show>
            )}
          />
        )}
      </For>
    </Scroll>
  )
}
