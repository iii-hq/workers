/** Which file of the worker's a name in a Markdown is (catalogue 14): the reference of vectors/nearby.json. */
import type { HostFile, NearbyFiles } from './types'

/** The path of `name`, as the file in `nearby.folder` says it; null when it is none. */
export declare function nearbyPath(nearby: NearbyFiles, name: string): string | null
/** The file that the host reads for the picture `name`; null when it is a link. */
export declare function nearbyFile(nearby: NearbyFiles, name: string): HostFile | null
