/**
 * Without a connection the machine hears nothing. What acts on it is locked until the connection is back, and one line
 * says so; reading, writing and moving around go on.
 */

import * as kit from '@iii-dev/console-ui'
import type { Host } from '@iii-dev/console-ui'
import { Unplug } from '@iii-workers/icons'
import { type ComponentProps, createContext, type ReactNode, useContext, useEffect, useState } from 'react'
import { SLOW_MS, useLasting } from './starting'
import { Hand, type HandState, NO_HAND } from './still'

export const HELD = "No connection to this machine: what acts on it is locked until it's back"

const Held = createContext(false)

/** True once a connection that was there has been gone for a moment; a blink says nothing. */
export function useDown(host: Host): boolean {
  const [lost, setLost] = useState(false)
  useEffect(() => {
    let was = false
    return host.iii.addConnectionStateListener?.((state) => {
      was ||= state === 'connected'
      setLost(was && state !== 'connected')
    })
  }, [host])
  return useLasting(lost, SLOW_MS)
}

/** What a press can count on: `held`, nothing that acts answers it; `hand`, the lists stay where they are under it. */
export function HeldProvider({ held, hand = NO_HAND, children }: { held: boolean; hand?: HandState; children: ReactNode }) {
  return (
    <Held.Provider value={held}>
      <Hand.Provider value={hand}>{children}</Hand.Provider>
    </Held.Provider>
  )
}

/** Whether what acts is locked, for what isn't a button: a key that sends, a menu that picks. */
export function useHeld(): boolean {
  return useContext(Held)
}

/** The line that says why, over what the page shows. */
export function HeldNote() {
  return (
    <div className="cp-shown-at" role="status">
      <span className="cp-asof">
        <Unplug size={16} aria-hidden="true" />
        No connection: buttons are locked
      </span>
    </div>
  )
}

/** `acts`: it does something on the machine, so it waits for the connection. */
type Acts<T> = T & { acts?: boolean }

export function Button({ acts, ...props }: Acts<ComponentProps<typeof kit.Button>>) {
  const held = useContext(Held) && acts
  return <kit.Button {...props} disabled={held || props.disabled} title={held ? HELD : props.title} />
}

export function IconButton({ acts, ...props }: Acts<ComponentProps<typeof kit.IconButton>>) {
  const held = useContext(Held) && acts
  return <kit.IconButton {...props} disabled={held || props.disabled} title={held ? HELD : props.title} />
}

export function Switch({ acts, ...props }: Acts<ComponentProps<typeof kit.Switch>>) {
  const held = useContext(Held) && acts
  return <kit.Switch {...props} disabled={held || props.disabled} title={held ? HELD : props.title} />
}

export function DropdownMenuItem({ acts, ...props }: Acts<ComponentProps<typeof kit.DropdownMenuItem>>) {
  const held = useContext(Held) && acts
  return <kit.DropdownMenuItem {...props} disabled={held || props.disabled} />
}
