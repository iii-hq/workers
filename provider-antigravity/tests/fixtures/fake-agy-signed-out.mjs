#!/usr/bin/env node
// Test double for a signed-out `agy` (its own file: childEnv strips any switch passed by env).
// `models` fails with the text agy 1.5.18 prints when no login exists.
if (process.argv[2] === '--version') {
  process.stdout.write('9.9.9\n');
  process.exit(0);
}
process.stderr.write('Error: Please sign in to view available models. Launch the CLI without arguments to sign in.\n');
process.exit(1);
