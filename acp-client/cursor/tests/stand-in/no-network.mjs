/** Loaded before the adapter: no test opens a connection, and one that tries says so. */
import { Socket } from 'node:net'

Socket.prototype.connect = () => {
  process._rawDebug('A CONNECTION WAS OPENED')
  throw new Error('no network in tests')
}
