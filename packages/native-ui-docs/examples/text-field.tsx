/**
 * TextField is uncontrolled: the text belongs to the host, `onChange` gets
 * each edit and `value` is only a write (keep it in a signal that onChange updates).
 */
import { Button, Card, Column, createSignal, defineApp, Page, Row, Scroll, Text, TextField } from '@iii-dev/native-ui'

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/

function Root() {
  const [name, setName] = createSignal('Ada')
  const [email, setEmail] = createSignal('')
  const [query, setQuery] = createSignal('')
  const [submitted, setSubmitted] = createSignal('')
  const [note, setNote] = createSignal('')
  const emailError = () => (email() && !EMAIL.test(email()) ? 'Not an email address' : undefined)
  return (
    <Page title="TextField">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <TextField
            label="Name"
            placeholder="Your name"
            value={name()}
            onChange={setName}
            leadingIcon="user"
            clearable
          />
          <Text role="small" tone="muted">{`Hello, ${name() || 'stranger'}!`}</Text>
          <TextField
            label="Email"
            placeholder="ada@example.com"
            keyboard="email"
            imeAction="next"
            value={email()}
            onChange={setEmail}
            hint="We never share it."
            error={emailError()}
          />
          <TextField
            placeholder="Search the catalogue"
            keyboard="search"
            imeAction="search"
            leadingIcon="search"
            clearable
            value={query()}
            onChange={setQuery}
            onSubmit={(text) => setSubmitted(text)}
          />
          <Text role="small" tone="muted">
            {submitted() ? `onSubmit: ${submitted()}` : 'Press Enter to submit the search'}
          </Text>
          <TextField label="Function id" mono value="docs::echo" hint="mono: the code font" />
          <TextField
            label="A note"
            lines={3}
            placeholder="Several lines (lines={3})"
            value={note()}
            onChange={setNote}
          />
          <Card>
            <Row align="center" gap={8}>
              <Text weight={1} role="small" tone="muted">
                {`${note().length} characters`}
              </Text>
              <Button small kind="ghost" enabled={note().length > 0} onPress={() => setNote('')}>
                Clear the note
              </Button>
            </Row>
          </Card>
          <TextField label="Disabled" value="Read only" enabled={false} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
