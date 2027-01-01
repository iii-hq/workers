import './private.js';
import packageJson from '../package.json' with { type: 'json' };
import { start } from './start.js';
import { signInWithSdk } from './store.js';

await start(signInWithSdk(packageJson.version));
