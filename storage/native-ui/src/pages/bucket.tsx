/** Inside a bucket: its service and how many files it has, its folders, and its wall. */
import {
  Chip,
  Column,
  createEffect,
  createMemo,
  EmptyState,
  For,
  IconButton,
  iii,
  type NodeRef,
  Page,
  type PageRef,
  Row,
  Scroll,
  Show,
  Spinner,
} from '@iii-dev/native-ui'
import { bucketMenu, findFile, openFolder } from '../actions'
import { FIND_KEY, filesTo, Header } from '../bring'
import { nameOf } from '../kinds'
import { bucketOf, buckets, readBuckets, serviceOf, useWall } from '../latest'
import { problemOf, type Remedy } from '../problem'
import { Trouble } from '../ui'
import { countOf, grouped } from '../words'
import { WallView } from './wall'

export function BucketPage(props: { page: PageRef }) {
  const name = String(props.page.params.bucket)
  const wall = useWall({ bucket: name })
  if (!buckets()) void readBuckets()
  const known = createMemo(() => wall.buckets().find((b) => b.bucket === name))
  const problem = createMemo(() => {
    const error = known()?.state === 'failed' ? known()?.error : wall.failure()
    return error ? problemOf({ stage: bucketOf(name)?.error_stage, ...error }, name) : null
  })
  const about = () => {
    const b = bucketOf(name)
    const k = known()
    return [b && serviceOf(b), k?.files !== undefined && countOf(k.files, k.all), b?.read_only && 'read-only']
      .filter(Boolean)
      .join(', ')
  }
  // Without the function that knows the newest files, a bucket is its folders.
  createEffect(() => {
    if (wall.off()) iii.nav.replace(props.page, 'folder', { bucket: name, prefix: '' })
  })
  const act = (what: Remedy) => {
    if (what === 'again') void wall.again()
    else if (what === 'edit') void iii.nav.push('editor', { name }).then(() => wall.again())
    else iii.nav.pop(props.page)
  }
  let more: NodeRef | undefined
  return (
    <Page
      title={name}
      subtitle={about()}
      testTag="bucket"
      shortcuts={[FIND_KEY]}
      onShortcut={() => findFile(name)}
      filesTo={problem() ? undefined : filesTo(name)}
      actions={
        <Row gap={4} align="center">
          <Header bucket={name} to={problem() ? undefined : filesTo(name)} />
          <IconButton
            ref={more}
            testTag="bucket-more"
            icon="ellipsis"
            label="More"
            onPress={() => void bucketMenu(more ?? null, name, () => void wall.again())}
          />
        </Row>
      }
      top={
        <Show when={!problem()}>
          <Scroll axis="horizontal" gap={8} padding={[8, 16, 8, 16]} testTag="folders">
            <For each={known()?.folders ?? []}>
              {(f) => (
                <Chip
                  icon="folder"
                  text={`${nameOf(f.prefix)} ${grouped(f.files)}`}
                  filesTo={filesTo(name, f.prefix)}
                  onPress={() => openFolder(name, f.prefix)}
                />
              )}
            </For>
            <Chip testTag="all-folders" icon="folder-tree" text="All folders" onPress={() => openFolder(name, '')} />
          </Scroll>
        </Show>
      }
    >
      <Show
        when={problem()}
        fallback={
          <Show
            when={!wall.loading()}
            fallback={
              <Column weight={1} align="center" justify="center">
                <Spinner testTag="loading" />
              </Column>
            }
          >
            <WallView
              wall={wall}
              inside
              empty={
                <EmptyState
                  testTag="no-file"
                  icon="folder-open"
                  title="Nothing here yet"
                  description="Files put in this bucket show here."
                />
              }
            />
          </Show>
        }
      >
        {(p) => <Trouble of={p()} onDo={act} />}
      </Show>
    </Page>
  )
}
