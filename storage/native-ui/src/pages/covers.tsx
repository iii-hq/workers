/** A cover for each bucket, the one with the newest file first, and "Another bucket" last. */
import {
  Box,
  Button,
  Column,
  createMemo,
  FileFace,
  For,
  Icon,
  IconButton,
  type IconName,
  iii,
  type JSX,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { bucketMenu } from '../actions'
import type { Bucket, Latest, LatestBucket } from '../api'
import { filesTo } from '../bring'
import { buckets, readBuckets, serviceOf } from '../latest'
import { covers, inside, type Piece } from '../layout'
import { type Nest, nest } from '../nest'
import { faceOf, hueOf } from '../piece'
import { type Problem, problemOf } from '../problem'
import { gap, isWide, Label, tall, unit } from '../ui'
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

/** What Row and Column make of a layout. */
function Nested(props: {
  of: Nest
  /** Its share of the row it is in. In a column a part has its own height: the pieces give it. */
  share?: number
  draw(piece: number): JSX.Element
}): JSX.Element {
  const of = props.of
  const share = props.share === undefined ? { width: -1 } : { weight: props.share, width: 0 }
  if ('piece' in of) return <Column {...share}>{props.draw(of.piece)}</Column>
  return of.across ? (
    <Row {...share} gap={gap()} align="start">
      {of.parts.map((p) => (
        <Nested of={p.of} share={p.share} draw={props.draw} />
      ))}
    </Row>
  ) : (
    <Column {...share} gap={gap()}>
      {of.parts.map((p) => (
        <Nested of={p.of} draw={props.draw} />
      ))}
    </Column>
  )
}

/** The files inside a cover: rows by hand, because each piece needs a height and only the script knows it. */
function Files(props: { files: readonly Latest[]; cover: Piece; height: number }) {
  const pieces = createMemo(() => inside(props.files.length, props.cover, isWide()))
  const face = (i: number) => {
    const [, y, , h] = pieces()[i]
    const height = Math.floor((props.height * h) / 1000) - (y + h < 1000 ? gap() : 0)
    const f = createMemo(() => faceOf(props.files[i]))
    return (
      <FileFace
        name={f().name}
        mime={f().mime ?? undefined}
        size={f().size}
        file={f().file ?? undefined}
        pictures={f().pictures ?? undefined}
        width={-1}
        height={height}
      />
    )
  }
  return <Show when={pieces().length > 0}>{<Nested of={nest(pieces())} draw={face} />}</Show>
}

function CoverView(props: { of: Cover; piece: Piece; onChanged(): void }) {
  const c = () => props.of
  const height = () => tall(props.piece[3])
  const problem = createMemo((): Problem | null => {
    const known = c().known
    const b = c().bucket
    if (known?.error && known.state === 'failed') return problemOf({ stage: b?.error_stage, ...known.error }, c().name)
    return b?.error ? problemOf({ code: 'BUCKET_UNAVAILABLE', message: b.error, stage: b.error_stage }, c().name) : null
  })
  const failed = () => problem()?.title ?? null
  const files = () => c().known?.files ?? 0
  const all = () => c().known?.all !== false
  const at = () => (failed() || !files() ? undefined : c().known?.latest_at)
  const below = () => {
    const why = failed()
    if (why) return why
    if (c().known?.state === 'reading' && !files()) return 'Reading…'
    // Just added: the next answer says how many.
    if (!c().known) return c().bucket ? serviceOf(c().bucket as Bucket) : ''
    if (!files()) return 'No files yet'
    // A narrow cover has no room for the whole sentence.
    return `${countOf(files(), all())}${props.piece[2] * unit() > 260 ? ', the last one' : ','}`
  }
  return (
    <Box height={height()} width={-1} filesTo={failed() ? undefined : filesTo(c().name)}>
      <Show
        when={!failed() && c().files.length > 0}
        fallback={
          <Column height={height()} width={-1} align="center" justify="center" visible={!failed()}>
            <Icon name={(c().bucket?.display?.icon ?? 'hard-drive') as IconName} size={28} hue={hueOf(c().name)} />
          </Column>
        }
      >
        <Files files={c().files} cover={props.piece} height={height()} />
      </Show>
      <Column height={height()} width={-1} justify="end" align="start">
        <Label>
          <Text role="heading" maxLines={1} overflow="middle">
            {c().name}
          </Text>
          <Row gap={4}>
            <Text role="small" maxLines={1}>
              {below()}
            </Text>
            <Show when={at()}>{(when) => <Timestamp role="small" at={Date.parse(when())} style="relative" />}</Show>
          </Row>
        </Label>
      </Column>
      <Text
        testTag={`cover-${c().name}`}
        text=" "
        height={height()}
        width={-1}
        a11yLabel={`${c().name}, ${files() && !failed() ? countOf(files(), all()) : below()}`}
        onPress={() => openBucket(c().name)}
        onLongPress={() => void bucketMenu(null, c().name, props.onChanged)}
      />
      <Show when={problem()}>
        {(why) => (
          <Column height={height() - 62} width={-1} padding={14} gap={12} align="start">
            <Text role="small" tone="secondary" maxLines={Math.max(1, Math.floor((height() - 62 - 72) / 18))}>
              {why().words}
            </Text>
            <Row gap={8} align="center">
              <Button
                testTag={`edit-${c().name}`}
                small
                icon="pencil"
                visible={why().remedies.includes('edit')}
                onPress={() => void iii.nav.push('editor', { name: c().name }).then(props.onChanged)}
              >
                Edit bucket
              </Button>
              <Show
                when={props.piece[2] * unit() > 260}
                fallback={
                  <IconButton
                    testTag={`again-${c().name}`}
                    icon="refresh-cw"
                    label="Try again"
                    onPress={() => props.onChanged()}
                  />
                }
              >
                <Button testTag={`again-${c().name}`} small icon="refresh-cw" onPress={() => props.onChanged()}>
                  Try again
                </Button>
              </Show>
            </Row>
          </Column>
        )}
      </Show>
    </Box>
  )
}

/** The page's own ground, with no edge: the catalogue has no line a script can put around a piece. */
const Another = (props: { height: number; onPress(): void }) => (
  <Box height={props.height} width={-1}>
    <Column height={props.height} width={-1} justify="end" padding={14} gap={2}>
      <Icon name="plus" size={18} />
      <Text role="strong">Another bucket</Text>
      <Text role="small" tone="muted" maxLines={1}>
        S3, R2 or Google Cloud
      </Text>
    </Column>
    <Text
      testTag="another"
      text=" "
      height={props.height}
      width={-1}
      a11yLabel="Another bucket"
      onPress={() => props.onPress()}
    />
  </Box>
)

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
            draw={(i) => (
              <Show when={list()[i]} fallback={<Another height={tall(pieces()[i][3])} onPress={another} />}>
                {(c) => <CoverView of={c()} piece={pieces()[i]} onChanged={changed} />}
              </Show>
            )}
          />
        )}
      </For>
    </Scroll>
  )
}
