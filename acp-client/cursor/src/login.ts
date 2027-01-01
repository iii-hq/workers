import { refused } from './errors.ts'
import type { Sdk } from './sdk.ts'

/** How the key is called in the person's dashboard at Cursor, with the time of the sign-in behind it. */
const KEY_NAME = 'iii'

/**
 * Cursor's own sign-in: a page the person opens in any browser, and a key of
 * iii's own once they said yes there. `show` hands the page's address on, and
 * says whether it was taken. The SDK keeps nothing of it.
 */
export async function signIn(
  cursor: Sdk['Cursor'],
  show: (url: string) => Promise<boolean>,
  signal: AbortSignal,
): Promise<string> {
  const unseen = new AbortController()
  const { promise: notShown, reject } = Promise.withResolvers<never>()
  const giveUp = () => {
    reject(refused("The link to Cursor's sign-in could not be shown."))
    unseen.abort()
  }
  const login = cursor.auth.login({
    openBrowser: false,
    onLoginUrl: (url) => {
      show(url).then((taken) => taken || giveUp(), giveUp)
    },
    signal: AbortSignal.any([signal, unseen.signal]),
    store: null,
    apiKeyName: KEY_NAME,
  })
  return (await Promise.race([login, notShown])).apiKey
}
