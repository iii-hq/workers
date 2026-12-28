import { AuthExpiredError, RateLimitExceededError } from '@1password/sdk';

// Why a call failed, in fixed words. Nothing here repeats a value, a name or
// what 1Password said, since any of them could end up in a log. `secrets` shows
// its caller three of these codes and no other: SECRET_NOT_FOUND, CALL_FAILED
// and TIMEOUT.

const PROBLEMS = {
  auth_failed: [
    'BACKEND_AUTH_FAILED',
    '1Password refused the service account token: it is wrong, expired or revoked.',
  ],
  caller_unknown: ['CALLER_LOOKUP_FAILED', 'The engine could not say which worker is calling.'],
  conflict: [
    'CALL_FAILED',
    '1Password refused the write because the vault was changed at the same moment.',
  ],
  forbidden: ['SECRET_FORBIDDEN', 'Only the secrets worker may call this function.'],
  not_found: ['SECRET_NOT_FOUND', 'No item is at that reference.'],
  other_item: [
    'SECRET_NOT_FOUND',
    'The item at that reference was not made for this secret, or its title was changed.',
  ],
  permission_denied: [
    'PERMISSION_DENIED',
    'The service account may not do this in the configured vault.',
  ],
  rate_limited: ['RATE_LIMITED', "The service account has reached 1Password's rate limit."],
  reference_invalid: ['REFERENCE_INVALID', 'That is not a reference into the configured vault.'],
  request_invalid: ['REQUEST_INVALID', 'The request does not have the fields this function takes.'],
  token_file_exposed: [
    'BACKEND_AUTH_FAILED',
    'Another user could read or replace the file OP_SERVICE_ACCOUNT_TOKEN_FILE names, so it is not used.',
  ],
  token_missing: [
    'BACKEND_AUTH_FAILED',
    'No service account token: set OP_SERVICE_ACCOUNT_TOKEN or OP_SERVICE_ACCOUNT_TOKEN_FILE.',
  ],
  unreachable: ['CALL_FAILED', '1Password did not answer, or answered with an error.'],
  value_missing: ['VALUE_MISSING', 'The item has no value in its password field.'],
  vault_ambiguous: [
    'VAULT_AMBIGUOUS',
    'More than one vault has the configured name. Set the id instead.',
  ],
  vault_not_found: [
    'VAULT_NOT_FOUND',
    'The service account sees no vault with the configured name or id.',
  ],
  vault_not_set: ['VAULT_NOT_SET', 'No vault is configured.'],
} as const satisfies Record<string, readonly [code: string, message: string]>;

export type Problem = keyof typeof PROBLEMS;

export class Refused extends Error {
  constructor(readonly problem: Problem) {
    super(PROBLEMS[problem][1]);
    this.name = 'Refused';
  }
}

export interface ErrorReply {
  error: { code: string; message: string };
}

export function errorReply(problem: Problem): ErrorReply {
  const [code, message] = PROBLEMS[problem];
  return { error: { code, message } };
}

// The SDK has a class for two of its failures and a plain Error for the rest,
// so those are told apart by the phrases its core uses.
const BY_PHRASE: readonly (readonly [Problem, RegExp])[] = [
  [
    'auth_failed',
    /service account token|not authenticated|session (seems )?expired|authentication error/i,
  ],
  ['not_found', /not found|couldn't be found/i],
  ['permission_denied', /permission/i],
  ['rate_limited', /rate limit|too many requests/i],
  ['conflict', /conflict occurred/i],
];

/** What an error the SDK threw means. */
export function problemOf(error: unknown): Problem {
  if (error instanceof Refused) return error.problem;
  if (error instanceof AuthExpiredError) return 'auth_failed';
  if (error instanceof RateLimitExceededError) return 'rate_limited';
  if (!(error instanceof Error)) return 'unreachable';
  return BY_PHRASE.find(([, phrase]) => phrase.test(error.message))?.[0] ?? 'unreachable';
}
