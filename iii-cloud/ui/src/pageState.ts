import type { Host } from '@iii-dev/console-ui'
import type { Hub } from './hub'

// Page only. The injected page gets its hub from setup, standalone renders create their own.
export const hubs = /* @__PURE__ */ new WeakMap<Host, Hub>()
export const memory = /* @__PURE__ */ new Map<string, string>()
export const dialogKeys = /* @__PURE__ */ new Map<string, string>()

/** Fields holding a typed value nobody saved yet (`useDraft`): leaving the page asks first. */
export const drafts = /* @__PURE__ */ new Set<symbol>()

let switchedFrom: string | null = null
/** Set to who was signed in when Switch account is confirmed (`useLeave` does it), `null` once they are not waiting: the sign-in screen names them. */
export const setSwitchedFrom = (who: string | null) => {
  switchedFrom = who
}
/** Who was signed in when the person chose Switch account, while that sign-in waits. */
export const getSwitchedFrom = () => switchedFrom
