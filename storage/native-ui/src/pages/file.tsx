/** A file, as far as the catalogue can show one; "No preview" for the rest. */
import {
  Button,
  CodeView,
  Column,
  createResource,
  createSignal,
  EmptyState,
  IconButton,
  Image,
  iii,
  Markdown,
  Match,
  type NodeRef,
  Page,
  type PageRef,
  Row,
  Scroll,
  Sheet,
  Show,
  Spinner,
  Video,
} from '@iii-dev/native-ui'
import { Switch } from 'solid-js'
import { copyLink, download, fileMenu } from '../actions'
import { failureOf, type Stored, storage, whole } from '../api'
import { endingOf, nameOf, shownAs, TEXT } from '../kinds'
import { problemOf } from '../problem'
import { textOf } from '../text'
import { Notice, Trouble } from '../ui'
import { Details } from './details'

export function FilePage(props: { page: PageRef }) {
  const { bucket, key, etag } = props.page.params as { bucket: string; key: string; etag?: string }
  const p = props.page.params
  const [file] = createResource(async (): Promise<Stored> => {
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
  const [info, setInfo] = createSignal(false)
  const [failed, setFailed] = createSignal(false)
  let more: NodeRef | undefined
  const name = nameOf(key)

  return (
    <Page
      title={name}
      subtitle={bucket}
      testTag="file"
      actions={
        <Row gap={4}>
          <IconButton icon="link" label="Copy link" testTag="copy" onPress={() => void copyLink(bucket, key)} />
          <IconButton icon="info" label="Details" testTag="info" onPress={() => setInfo(true)} />
          <IconButton
            ref={more}
            icon="ellipsis"
            label="More"
            testTag="more"
            onPress={() => {
              const f = file()
              if (f)
                void fileMenu(more ?? null, f, {
                  taken: () => false,
                  changed: () => iii.nav.pop(props.page, 'changed'),
                })
            }}
          />
        </Row>
      }
    >
      <Show
        when={!file.error}
        fallback={
          <Trouble
            of={{ ...problemOf(failureOf(file.error), bucket), title: 'Couldn’t open this file' }}
            onDo={() => iii.nav.pop(props.page)}
          />
        }
      >
        <Show
          when={file()}
          fallback={
            <Column weight={1} align="center" justify="center">
              <Spinner testTag="loading" />
            </Column>
          }
        >
          {(f) => (
            <>
              <Switch fallback={<NoPreview file={f()} />}>
                <Match when={failed()}>
                  <NoPreview file={f()} />
                </Match>
                <Match when={shownAs(f()) === 'picture'}>
                  <Image
                    testTag="picture"
                    file={whole(f())}
                    zoom
                    weight={1}
                    width={-1}
                    a11yLabel={name}
                    onError={() => setFailed(true)}
                  />
                </Match>
                <Match when={shownAs(f()) === 'video'}>
                  <Column weight={1} justify="center" padding={16}>
                    <Video testTag="video" src={whole(f())} label={name} width={-1} />
                  </Column>
                </Match>
                <Match when={shownAs(f()) === 'markdown' || shownAs(f()) === 'code'}>
                  <Words file={f()} markdown={shownAs(f()) === 'markdown'} />
                </Match>
              </Switch>
              <Sheet open={info()} title={name} onDismiss={() => setInfo(false)}>
                <Details of={f()} />
              </Sheet>
            </>
          )}
        </Show>
      </Show>
    </Page>
  )
}

function Words(props: { file: Stored; markdown: boolean }) {
  const f = props.file
  const [text] = createResource(async () => textOf((await storage.read(f.bucket, f.key, 0, TEXT)).data))
  return (
    <Show
      when={!text.error}
      fallback={
        <Trouble
          of={{ ...problemOf(failureOf(text.error), f.bucket), title: 'Couldn’t read this file', remedies: [] }}
          onDo={() => {}}
        />
      }
    >
      <Show
        when={text() !== undefined}
        fallback={
          <Column weight={1} align="center" justify="center">
            <Spinner testTag="loading" />
          </Column>
        }
      >
        <Show when={f.size > TEXT}>
          <Notice
            tag="cut"
            text="Only the start of this file is here."
            act={{ label: 'Download', run: () => void download(f) }}
          />
        </Show>
        <Scroll weight={1} padding={16}>
          <Show
            when={props.markdown}
            fallback={
              <CodeView testTag="code" text={text() ?? ''} language={endingOf(nameOf(f.key))} lineNumbers selectable />
            }
          >
            <Markdown testTag="markdown" text={text() ?? ''} selectable />
          </Show>
        </Scroll>
      </Show>
    </Show>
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
