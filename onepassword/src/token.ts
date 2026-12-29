import { createHash } from 'node:crypto';
import { closeSync, constants, fstatSync, openSync, readFileSync, statSync } from 'node:fs';
import { dirname } from 'node:path';

export type Token =
  | { value: string; tag: string }
  | { problem: 'token_missing' | 'token_file_exposed' };

const OTHERS_MAY_WRITE = 0o022;
const OTHERS_MAY_DO_ANYTHING = 0o077;

/** A symbolic link is refused, and a pipe holds nothing up. Windows has neither flag. */
const OPEN = constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0);

/** Only this process's user can read the open file, or put another in its place. */
function isPrivate(open: number, path: string): boolean {
  if (process.platform === 'win32') return true;
  const uid = process.getuid?.();
  const file = fstatSync(open);
  const folder = statSync(dirname(path));
  return (
    file.isFile() &&
    file.uid === uid &&
    folder.uid === uid &&
    (file.mode & OTHERS_MAY_DO_ANYTHING) === 0 &&
    (folder.mode & OTHERS_MAY_WRITE) === 0
  );
}

function found(value: string): Token {
  // The tag tells one token from the next without holding on to either.
  const tag = createHash('sha256').update(value).digest('hex').slice(0, 16);
  return { value, tag };
}

/**
 * The service account token: OP_SERVICE_ACCOUNT_TOKEN, else the first line of
 * the file OP_SERVICE_ACCOUNT_TOKEN_FILE names. Read for every call, so a
 * token that is added or replaced is used without a restart. It is no setting
 * and no secret:// reference: it opens the vault those are kept in.
 */
export function readToken(env: NodeJS.ProcessEnv = process.env): Token {
  const given = env.OP_SERVICE_ACCOUNT_TOKEN?.trim();
  if (given) return found(given);
  const path = env.OP_SERVICE_ACCOUNT_TOKEN_FILE?.trim();
  if (!path) return { problem: 'token_missing' };
  let open: number | undefined;
  try {
    // Looked at and read as the one file that was opened: the path can lead to another by then.
    open = openSync(path, OPEN);
    if (!isPrivate(open, path)) return { problem: 'token_file_exposed' };
    const line = readFileSync(open, 'utf8').split(/\r?\n/, 1)[0]?.trim();
    return line ? found(line) : { problem: 'token_missing' };
  } catch (error) {
    // A link, or a file of somebody else: there is one, and its owner or mode is wrong.
    const isThere = ['ELOOP', 'EACCES'].includes((error as NodeJS.ErrnoException).code ?? '');
    return { problem: isThere ? 'token_file_exposed' : 'token_missing' };
  } finally {
    if (open !== undefined) closeSync(open);
  }
}
