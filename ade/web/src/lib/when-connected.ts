import type { IiiClient } from '@/lib/iii-client'

/** Resolves when `client` is connected; at once when it is already. */
export async function whenConnected(
  client: Pick<IiiClient, 'addConnectionStateListener'>,
): Promise<void> {
  let off = () => {}
  await new Promise<void>((resolve) => {
    off = client.addConnectionStateListener((state) => {
      if (state === 'connected') resolve()
    })
  })
  off()
}
