import { Button, type FunctionCallMessage, type Host, StatusPanel, useConfirm } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { type Api, createApi } from './api'
import { SignIn } from './SignIn'
import { setDisabled } from './save'
import { createSignInStore, neededSignIn, type SignInStore, serverOf, signInNotice } from './sign-in-call'

/** Shows a sign-in in the chat, under the call that failed for it. A server that wants one without a call having
 * failed is the MCP client page's to show. Only calls to servers that wanted a sign-in since this script started are
 * claimed: the console reads the whole result of every old call a renderer like this claims. */
export function registerSignInCalls(host: Host): () => void {
  const api = createApi(host.iii)
  const store = createSignInStore(host.iii, api)
  let claimed = store.get().asked
  let off = () => {}
  const stop = store.subscribe(() => {
    const { asked } = store.get()
    if (asked.size === claimed.size) return
    claimed = asked
    const before = off
    off = host.functionCalls.register({
      id: 'mcp-client/page.js#sign-in',
      isMatch: (functionId) => asked.has(serverOf(functionId) ?? ''),
      tryRender: (message) => {
        const name = neededSignIn(message)
        return name === null ? null : <SignInCall api={api} store={store} name={name} call={message} />
      },
      metadata: { display: true },
    })
    before()
  })
  return () => {
    stop()
    off()
    store.dispose()
  }
}

export function SignInCall(props: {
  api: Api
  store: SignInStore
  name: string
  call: Pick<FunctionCallMessage, 'id' | 'createdAt'>
}) {
  const { api, store, name } = props
  const { id, createdAt } = props.call
  const now = useSyncExternalStore(store.subscribe, store.get, store.get)
  const { confirm, dialog } = useConfirm()
  const [working, setWorking] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const section = useRef<HTMLElement>(null)
  // Before it is painted, so that never two of them offer the same sign-in.
  useLayoutEffect(() => {
    const chat = section.current?.closest('[data-chat-session-id]')?.getAttribute('data-chat-session-id') ?? ''
    return store.show({ id, createdAt, server: name, chat })
  }, [store, name, id, createdAt])
  const notice = signInNotice(name, id, now)
  const over = notice.kind === 'over'
  useEffect(() => {
    if (over) setFailure(null)
  }, [over])

  const turnOff = async () => {
    const ok = await confirm({
      title: `Turn off ${name}?`,
      description: 'No agent in any chat can use it until someone turns it on again on the MCP client page.',
      confirmLabel: 'Turn off',
    })
    if (!ok) return
    setWorking(true)
    setFailure(null)
    try {
      await setDisabled(api, name, true)
    } catch (err) {
      setFailure(errorMessage(err))
    } finally {
      setWorking(false)
    }
  }

  return (
    <section ref={section} className="mcp-ui-call" aria-label={`${name} sign-in`}>
      {notice.kind === 'over' ? (
        <p role="status" className="mcp-ui-quiet-line">
          {notice.text}
        </p>
      ) : (
        <>
          <p>{name} needs a sign-in before agents can use it.</p>
          <div className="mcp-ui-call-actions">
            {/* A press in here is the start of a sign-in: a later failed call must not take it away. */}
            <div onClickCapture={() => store.hold(name, id)}>
              <SignIn api={api} server={notice.server} startSignal={0} />
            </div>
            <Button size="sm" variant="ghost" disabled={working} onClick={() => void turnOff()}>
              Turn off
            </Button>
          </div>
          {failure ? (
            <StatusPanel variant="alert" role="alert" headline={`Could not turn off ${name}`} detail={failure} />
          ) : null}
        </>
      )}
      {dialog}
    </section>
  )
}
