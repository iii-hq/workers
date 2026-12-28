import { AuthExpiredError, RateLimitExceededError } from '@1password/sdk';
import { expect, it } from 'vitest';
import { problemOf } from '../src/problems.js';

// The phrases are those in @1password/sdk-core 0.6.0.
it.each([
  [new AuthExpiredError('any words'), 'auth_failed'],
  [new RateLimitExceededError('any words'), 'rate_limited'],
  [new Error('invalid service account token, please make sure you provide …'), 'auth_failed'],
  [new Error('you are not authenticated'), 'auth_failed'],
  [new Error('session seems expired even after retrying'), 'auth_failed'],
  [new Error('resource not found'), 'not_found'],
  [new Error("item couldn't be found"), 'not_found'],
  [new Error("you don't have the right permissions to access this resource"), 'permission_denied'],
  [new Error('rate limit exceeded'), 'rate_limited'],
  [new Error('data conflict occurred on the server: …'), 'conflict'],
  [new Error('a conflict occurred on the server'), 'conflict'],
  [new Error('the service is temporarily unavailable'), 'unreachable'],
  ['no error at all', 'unreachable'],
])('%s is %s', (error, problem) => {
  expect(problemOf(error)).toBe(problem);
});
