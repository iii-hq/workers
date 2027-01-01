import { z } from 'zod';

export const configSchema = z.strictObject({
  vault: z
    .string()
    .trim()
    .default('')
    .describe(
      'The 1Password vault that keeps the values, by name or id. Items are read and deleted only there: after a change, secrets kept in the vault before cannot be read until it is changed back.',
    ),
});
export type Config = z.infer<typeof configSchema>;
