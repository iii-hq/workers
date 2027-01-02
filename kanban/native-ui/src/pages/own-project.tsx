/**
 * One project on a page of its own, in a tab of the Viewer that began with a ticket: the root's page of a project, for
 * this one whatever the root shows. `params`: the project, and the milestone that was touched.
 */

import {
  Button,
  createEffect,
  createMemo,
  type JsonObject,
  onCleanup,
  Page,
  Row,
  Show,
  StatusPanel,
} from '@iii-dev/native-ui'
import { projectHue } from '../format'
import { keep, rooted } from '../ground'
import { Loading, Square } from '../pieces'
import { followProject, known, NOT_FOUND, OwnProject, pickMilestone } from '../pulse'
import { online, projectOf } from '../state'
import { Blank, EDGE } from '../ui'
import { ProjectPulse } from './project'

const text = (value: unknown) => (typeof value === 'string' ? value : '')

export function OwnProjectPage(props: { params: JsonObject }) {
  const id = text(props.params.project)
  const milestone = text(props.params.milestone)
  createEffect(() => {
    if (!rooted()) onCleanup(keep())
  })
  if (milestone) pickMilestone(id, milestone)
  const { read, failed, reading } = followProject(id)
  const row = createMemo(() => known(id)?.projects.find((p) => p.id === id))
  const gone = () => NOT_FOUND.test(failed() ?? '')
  return (
    <Page
      testTag="own-project"
      title={projectOf(id)?.name ?? row()?.name ?? 'Project'}
      leading={
        <Row padding={[0, 4, 0, 0]}>
          <Square hue={projectHue(row()?.color ?? projectOf(id)?.color)} />
        </Row>
      }
      top={
        <Show when={!gone() && failed()}>
          {(why: () => string) => (
            <StatusPanel
              testTag="own-error"
              variant="alert"
              headline="Couldn't read the project"
              detail={why()}
              padding={[8, EDGE]}
              action={
                <Button testTag="own-retry" small loading={reading()} enabled={online()} onPress={() => void read()}>
                  Retry
                </Button>
              }
            />
          )}
        </Show>
      }
    >
      <Show
        when={row() && !gone()}
        fallback={
          <Show when={gone()} fallback={<Show when={!failed()}>{<Loading tag="own-loading" />}</Show>}>
            <Blank tag="own-gone" icon="folder" title="This project is gone" words="It was deleted." />
          </Show>
        }
      >
        <OwnProject.Provider value={{ id, failed, reading }}>
          <ProjectPulse />
        </OwnProject.Provider>
      </Show>
    </Page>
  )
}
