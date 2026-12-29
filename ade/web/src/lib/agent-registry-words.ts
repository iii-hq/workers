/** The words of installing an agent of the public ACP registry in the ADE. */

import type { Install } from '@/lib/backend/acp-registry'

export const SECTION = 'Agents from the registry'
export const SECTION_ABOUT =
  'The ACP registry is a public list of coding agents. iii shows what would come and from where before it installs one.'
export const UPDATE_BY_ITSELF = 'Update by itself'
export const UPDATE_RISK =
  "Someone who takes over the publisher's account, or that of a package it uses, could send a version nobody looks at first."
export function updatedFrom(version: string, when: string): string {
  return `Updated from ${version} on ${when}.`
}
export const ADD_AGENT = 'Add an agent'

/** The one dialog for everything one can add. */
export function add(agents: boolean): string {
  return agents ? 'Add an agent or a provider' : 'Add a provider'
}
export const WAITING = 'On this computer, not ready yet'
export const AGENTS = 'Agents'
export const PROVIDERS = 'Model providers, for iii’s own chats'
export const OWN_PROVIDERS = 'Those you have'
export const REST = 'More agents'
export function showRest(count: number): string {
  return `Show ${count} more from the ACP registry`
}

export function search(agents: boolean): string {
  return agents ? 'Search agents and providers…' : 'Search providers…'
}
export const SEARCHING = 'Reading the registry…'
export const NONE_TITLE = 'Nothing fits'
export const NONE_BODY = 'Try fewer or other words.'
export function more(count: number): string {
  return count === 1
    ? 'One more fits. Search for it by name.'
    : `${count} more fit. Search for one by name.`
}
export function oldList(date: string): string {
  return `This is the list of ${date}.`
}
export const UNREAD = 'The installed agents can’t be read right now.'
export const ADDED = 'Added'
export const INSTALLING = 'Installing'
export const HERE = 'Already here'

/** While npm lists the packages of one agent, or its publisher is asked. */
export function looking(npm: boolean): string {
  return npm
    ? 'Looking inside the package, nothing is started. This can take a few minutes.'
    : 'Asking the publisher about the download. Nothing is downloaded yet.'
}

/** While Install waits: the worker holds the page against today's. */
export function looksAgain(npm: boolean): string {
  return npm
    ? 'Checking that nothing changed since you looked. npm can take a few minutes for that.'
    : 'Checking that nothing changed since you looked.'
}

export function packages(count: number): string {
  return count === 1
    ? 'One package from npm’s registry'
    : `${count} packages from npm’s registry`
}
export const UNKNOWN_SIZE = 'The publisher doesn’t say'

export function doing(step: string): string {
  switch (step) {
    case 'downloading':
      return 'Downloading'
    case 'checking':
      return 'Checking what arrived'
    case 'starting':
      return 'Starting it once, to learn its models'
    default:
      return 'Installing'
  }
}
export const CLOSE_GOES_ON =
  'You can close this window: the install goes on. Settings and the window for adding an agent show it again.'

export const UNSIGNED_TITLE = 'Nobody signed this program'
export function unsigned(name: string): string {
  return `macOS finds no signature on ${name}, so nobody vouches for who made it. It hasn’t started yet. Without an answer the install ends after 15 minutes.`
}
export const START_ANYWAY = 'Start it anyway'
/** What three buttons do, for whoever presses them for the person (`data-agent-confirm`). */
export function startsUnsigned(name: string): string {
  return `Starts ${name}, which nobody has signed`
}
export function installs(
  name: string,
  version: string,
  address: string | undefined,
): string {
  return `Installs ${name} ${version}${address ? ` from ${address}` : ''}`
}
export function letsChatsUse(
  name: string,
  version: string,
  address: string,
): string {
  return `Lets chats use ${name} ${version} from ${address}`
}
export const DONT_START = 'Don’t start it'

export function notInstalled(what: string, again: boolean): string {
  return `${what} wasn’t installed${again ? ' again' : ''}`
}
/** How an install stands, in a few words for its row. */
export function stands(install: Install, now: string | null): string {
  switch (install.step) {
    case 'downloading':
      return install.size
        ? `Downloading ${install.version}, ${Math.min(100, Math.floor((install.bytes / install.size) * 100))} %`
        : `Downloading ${install.version}`
    case 'unsigned':
      return `${UNSIGNED_TITLE}. It waits for your answer.`
    case 'failed':
      return `${notInstalled(install.version, install.version === now)}. ${install.problem ?? ''}`
    default:
      return `Installing ${install.version}`
  }
}
/** For files that are damaged, or that the agent changed itself. */
export const INSTALL_AGAIN = 'Install again'
export const CHANGED = 'Its files were changed, so it doesn’t start.'
export function installLabel(version: string, now: string | null): string {
  if (now === version) return `Install ${version} again`
  return `${now ? 'Update to' : 'Install'} ${version}`
}
/** `changed`: the files of the version chats have don't start any more. */
export function waits(next: string, now: string, changed: boolean): string {
  if (next === now) return `${next} was installed again and waits for you.`
  return `${next} is installed and waits for you. ${changed ? `${now} doesn’t start: its files were changed.` : `Chats use ${now}.`}`
}
export function goBack(before: string, now: string | undefined): string {
  return before === now
    ? 'Go back to the files from before'
    : `Go back to ${before}`
}
export const WAITS_FOR_YES = 'Installed. No chat uses it before you say so.'
export function gone(name: string): string {
  return `${name} isn’t being installed any more. It was stopped, removed or taken into use in another window.`
}

export const KEPT_NOTHING = 'Nothing of it was kept.'
export function keptOld(version: string, failed: string): string {
  if (version === failed) return 'The files from before stay as they are.'
  return `${version} stays as it is.`
}

export function firstWaits(name: string): string {
  return `${name} was installed and started once. No chat uses it before you say so.`
}
export function nextWaits(next: string, now: string, changed: boolean): string {
  if (next === now) {
    return `${next} was installed again and started once. Open chats take the new files with their next message.`
  }
  return `${next} was installed and started once. Open chats take it with their next message.${changed ? '' : ` You can go back to ${now} at any time.`}`
}
export function takeLabel(next: string, now: string | null): string {
  if (next === now) return 'Use the new files'
  return now ? `Switch to ${next}` : 'Use it in chats'
}
export function inChats(name: string): string {
  return `You can pick ${name} for a new chat now.`
}
export const NOT_READY =
  'Chats may use it now, but it isn’t ready. Its row under Harnesses follows how it is.'
export function signIn(name: string): string {
  return `${name} needs you to sign in first.`
}

export function removeTitle(name: string): string {
  return `Remove ${name}?`
}
export function removed(name: string): string {
  return `${name} is removed`
}
export function removeBody(name: string, chats: number): string {
  const used =
    chats === 0
      ? 'Its chats stay readable.'
      : chats === 1
        ? 'One chat uses it and stays readable.'
        : `${chats} chats use it and stay readable.`
  return `iii stops ${name} and deletes its files. ${used} The agent’s own settings and sign-in stay on that computer.`
}
