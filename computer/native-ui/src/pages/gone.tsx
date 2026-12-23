/** A computer that was open and is not any more. */
import { Button, EmptyState, iii, Page } from '@iii-dev/native-ui'

export const Gone = () => (
  <Page title="Computer">
    <EmptyState
      testTag="gone"
      icon="monitor"
      title="This computer is not open any more"
      description="Somebody stopped it, or nobody used it for a while. What was done on it stays in What they did."
      actions={
        <Button testTag="back" onPress={() => iii.nav.popToRoot()}>
          See the others
        </Button>
      }
    />
  </Page>
)
