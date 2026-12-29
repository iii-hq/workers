/** The words of an ACP agent's sign-in and sign-out in the ADE. */

export function title(name: string): string {
  return `Sign in to ${name}`
}
export function signedIn(name: string): string {
  return `${name} is signed in`
}
export function failed(name: string): string {
  return `${name} could not sign in`
}
export const CANCELLED = 'This sign-in was cancelled'
export const OVER = 'This sign-in is over.'

export function starting(name: string): string {
  return `Starting ${name}…`
}
export const CHOOSE = 'How do you want to sign in?'
export function checking(name: string): string {
  return `Checking that ${name} works…`
}
export const WAITING_LINK = 'Waiting for you to finish there…'
export function waiting(name: string, noDisplay: boolean): string {
  return noDisplay
    ? `Waiting for ${name}… The computer that runs iii has no display, so a browser page cannot open there.`
    : `Waiting for ${name}… If a browser page is needed, it opens on the computer that runs iii.`
}
export const CLOSE_GOES_ON = 'You can close this window: the sign-in goes on.'

/** The link's button: the host, so the person sees where it goes. */
export function open(host: string): string {
  return `Open ${host} ↗`
}
export const CONTINUE = 'Continue'
export const COPY = 'Copy'
export const COPIED = 'Copied'
export const COPY_LINK = 'Copy link'
export const LINK_COPIED = 'Link copied'
export const OTHER_WAY = 'Try another way'
export const TRY_AGAIN = 'Try again'
export const CANCEL = 'Cancel'
export const CLOSE = 'Close'
export const DONE = 'Done'

export function signOutTitle(name: string): string {
  return `Sign out of ${name}?`
}
/** `keptKey`: its sign-in is a key that iii keeps for it. */
export function signOutBody(name: string, keptKey: boolean): string {
  if (keptKey)
    return `iii deletes its key for ${name}. Its chats need a new sign-in at their next message.`
  return `This signs ${name} out on this computer, also outside iii. Its chats need a new sign-in at their next message.`
}
export const SIGN_OUT = 'Sign out'
export const SIGNING_OUT = 'Signing out…'

export function terminalLabel(name: string): string {
  return `Sign-in terminal of ${name}`
}
export const LEAVE_TERMINAL = 'Press F6 to leave the terminal.'
export const TYPE_HERE = 'Paste or type here…'
export const SEND = 'Send'
export const NOT_NOW = 'Not now'
export function finishInCommand(name: string): string {
  return `Finish the sign-in in ${name}'s own command below. It can close by itself once ${name} is signed in. If it stays open after that, quit the command.`
}
export const TERMINAL_NOT_LOADED =
  'The terminal could not be loaded. Reload the page.'
