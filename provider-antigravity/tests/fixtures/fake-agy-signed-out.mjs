#!/usr/bin/env node
// Test double for a signed-out `agy` (its own file: childEnv strips any switch passed by env).
// `models` and `usage` fail with the texts agy prints when no login exists (1.5.18, 1.5.22).
if (process.argv[2] === '--version') {
  process.stdout.write('9.9.9\n');
  process.exit(0);
}
const what = process.argv[2] === 'usage' ? 'account usage' : 'available models';
process.stderr.write(`Error: Please sign in to view ${what}. Launch the CLI without arguments to sign in.\n`);
process.exit(1);
