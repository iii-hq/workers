/** A file, whole: a picture and a film in pieces of their own, anything else in the app's viewer. */
import {
  Button,
  Column,
  createMemo,
  createResource,
  createSignal,
  EmptyState,
  FileView,
  IconButton,
  Image,
  iii,
  Match,
  type NodeRef,
  Page,
  type PageRef,
  Row,
  Sheet,
  Show,
  Spinner,
  Video,
} from '@iii-dev/native-ui'
import { Switch } from 'solid-js'
import { among, copyLink, download, fileMenu } from '../actions'
import { failureOf, type Stored, storage, whole } from '../api'
import { nameOf, shownAs } from '../kinds'
import { problemOf } from '../problem'
import { Trouble } from '../ui'
import { asItIs } from '../version'
import { Details } from './details'

export function FilePage(props: { page: PageRef }) {
  const { bucket, key, etag } = props.page.params as { bucket: string; key: string; etag?: string }
  const p = props.page.params
  const [first] = createResource(async (): Promise<Stored> => {
    if (etag)
      return {
        bucket,
        key,
        etag,
        size: Number(p.size),
        last_modified: String(p.at),
        content_type: p.type as string | null,
      }
    return { bucket, key, ...(await storage.head(bucket, key)) }
  })
  const files = among()
  /** The one that the arrows went to. */
  const [gone, setGone] = createSignal<Stored>()
  const name = () => nameOf(gone()?.key ?? key)
  /** As it is now, for all of the page; none until it is known. */
  const [now, wrong] = asItIs(() => gone() ?? (first.error ? undefined : first()))
  /** The one so many places on, in the list as it is now. */
  const beside = (by: number): Stored | undefined => {
    const f = gone() ?? { bucket, key }
    const all = files()
    const at = all.findIndex((o) => o.bucket === f.bucket && o.key === f.key)
    return at < 0 ? undefined : all[at + by]
  }
  const more = createMemo(() => ({ before: !!beside(-1), after: !!beside(1) }))
  const step = (by: number) => {
    const next = beside(by)
    if (next) setGone(next)
  }
  const [info, setInfo] = createSignal(false)
  let dots: NodeRef | undefined

  return (
    <Page
      title={name()}
      subtitle={gone()?.bucket ?? bucket}
      testTag="file"
      shortcuts={[
        { id: 'before', keys: 'arrowleft', label: 'The file before' },
        { id: 'after', keys: 'arrowright', label: 'The file after' },
      ]}
      onShortcut={(id: string) => step(id === 'after' ? 1 : -1)}
      actions={
        <Row gap={4}>
          <Show when={more().before || more().after}>
            <IconButton
              icon="chevron-left"
              label="The file before"
              testTag="before"
              enabled={more().before}
              onPress={() => step(-1)}
            />
            <IconButton
              icon="chevron-right"
              label="The file after"
              testTag="after"
              enabled={more().after}
              onPress={() => step(1)}
            />
          </Show>
          <IconButton
            icon="link"
            label="Copy link"
            testTag="copy"
            onPress={() => void copyLink(gone()?.bucket ?? bucket, gone()?.key ?? key)}
          />
          <IconButton icon="info" label="Details" testTag="info" onPress={() => setInfo(true)} />
          <IconButton
            ref={dots}
            icon="ellipsis"
            label="More"
            testTag="more"
            onPress={() => {
              const f = now()
              if (f)
                void fileMenu(dots ?? null, f, {
                  taken: () => false,
                  changed: () => iii.nav.pop(props.page, 'changed'),
                })
            }}
          />
        </Row>
      }
    >
      <Show
        when={gone() || !first.error}
        fallback={
          <Trouble
            of={{ ...problemOf(failureOf(first.error), bucket), title: 'Couldn’t open this file' }}
            onDo={() => iii.nav.pop(props.page)}
          />
        }
      >
        <Show
          when={now()}
          fallback={
            <Column weight={1} align="center" justify="center">
              <Spinner testTag="loading" />
            </Column>
          }
        >
          {(f) => (
            <>
              <Whole file={f()} more={more()} onStep={step} onWrong={wrong} />
              <Sheet open={info()} title={name()} onDismiss={() => setInfo(false)}>
                <Details of={f()} />
              </Sheet>
            </>
          )}
        </Show>
      </Show>
    </Page>
  )
}

function Whole(props: {
  file: Stored
  more: { before: boolean; after: boolean }
  onStep(by: number): void
  onWrong(why: string): void
}) {
  const f = () => props.file
  /** The picture that couldn't be drawn, in the version that couldn't. */
  const [failed, setFailed] = createSignal<string>()
  const idOf = (it: Stored) => `${it.bucket}/${it.key}/${it.etag}`
  const as = createMemo(() => (failed() === idOf(f()) ? 'none' : shownAs(f())))
  return (
    <Switch
      fallback={
        <FileView
          testTag="viewer"
          weight={1}
          width={-1}
          file={whole(f())}
          name={nameOf(f().key)}
          mime={f().content_type ?? undefined}
          size={f().size}
          more={props.more}
          none={<NoPreview file={f()} />}
          onStep={(by: number) => props.onStep(by)}
          onError={(why: string) => props.onWrong(why)}
        />
      }
    >
      <Match when={as() === 'none'}>
        <NoPreview file={f()} />
      </Match>
      <Match when={as() === 'picture'}>
        <Image
          testTag="picture"
          file={whole(f())}
          zoom
          weight={1}
          width={-1}
          a11yLabel={nameOf(f().key)}
          onError={(why: string) => {
            setFailed(idOf(f()))
            props.onWrong(why)
          }}
        />
      </Match>
      <Match when={as() === 'video'}>
        <Column weight={1} justify="center" padding={16}>
          <Video
            testTag="video"
            src={whole(f())}
            label={nameOf(f().key)}
            width={-1}
            onError={(why: string) => props.onWrong(why)}
          />
        </Column>
      </Match>
    </Switch>
  )
}

const NoPreview = (props: { file: Stored }) => (
  <EmptyState
    testTag="no-preview"
    icon="file"
    title="No preview"
    description="Download it to open it with another program."
    actions={
      <Button testTag="download" icon="download" onPress={() => void download(props.file)}>
        Download
      </Button>
    }
  />
)
