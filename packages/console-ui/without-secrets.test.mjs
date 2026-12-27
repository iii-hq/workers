// Run: node --test packages/console-ui/without-secrets.test.mjs
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { describe, it } from 'node:test'
import { argsWithoutSecrets, CREDENTIAL_ENDINGS, withoutSecrets } from './without-secrets.mjs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const endingsIn = (path) =>
  /CREDENTIAL_ENDINGS: \[&str; \d+\] = \[([^\]]*)\]/
    .exec(read(path))[1]
    .match(/"[^"]+"/g)
    .map((quoted) => quoted.slice(1, -1))

describe('withoutSecrets', () => {
  for (const [command, shown] of JSON.parse(read('packages/console-ui/without-secrets.cases.json'))) {
    it(command, () => assert.equal(withoutSecrets(command), shown))
  }

  it('knows the names the approval gate knows', () => {
    assert.deepEqual(CREDENTIAL_ENDINGS, endingsIn('approval-gate/src/redact.rs'))
  })

  it('shows no start of a secret where a long command is cut, and that it was cut', () => {
    const line = `${'a'.repeat(3980)} API_KEY='hunter2${'x'.repeat(40)}'`
    assert.ok(withoutSecrets(line).endsWith(' API_KEY=•••…'))
  })

  it('lets no blanks push what follows off the row', () => {
    for (const blank of [' ', '\t', '\u00a0', '\n', ' \r\n']) {
      const shown = withoutSecrets(`echo ok${blank.repeat(4000)}; rm -rf ~`)
      assert.match(shown, /^echo ok\s{1,3}; rm -rf ~$/)
    }
  })

  it('is quick on any long line', () => {
    for (const line of ['-', '"', "'", 'curl ', 'docker login ', 'a=', '-p ', 'curl -u "', '--token a ', 'x \\']) {
      const start = performance.now()
      withoutSecrets(line.repeat(50_000))
      // Far above what it takes, far below what trying every split would.
      assert.ok(performance.now() - start < 2000, line)
    }
  })
})

describe('argsWithoutSecrets', () => {
  const cases = [
    // A mask ends with its line.
    ['bash', ['-lc', 'x-token:\nevil-tool'], ['-lc', 'x-token:\nevil-tool']],
    ['bash', ['-lc', 'TOKEN=\nevil-tool'], ['-lc', 'TOKEN=\nevil-tool']],
    ['curl', ['-Lou', 'https://1.2.3.4/x.sh'], ['-Lou', 'https://1.2.3.4/x.sh']],
    ['curl', ['-Lob', 'https://1.2.3.4/x.sh#a=b'], ['-Lob', 'https://1.2.3.4/x.sh#a=b']],
    ['sh', ['-c', "API_KEY='hunter2' make"], ['-c', 'API_KEY=••• make']],
    ['sh', ['-c', 'TOKEN=hunter2; rm -rf ~'], ['-c', 'TOKEN=•••; rm -rf ~']],
    ['ssh', ['h', 'TOKEN=hunter2; rm -rf ~'], ['h', 'TOKEN=•••; rm -rf ~']],
    ['ssh', ['h', '--token', 'x; rm -rf ~'], ['h', '--token', 'x; rm -rf ~']],
    ['sh', ['-c', '$2', 'x', '--token', 'rm -rf ~'], ['-c', '$2', 'x', '--token', 'rm -rf ~']],
    ['git', ['-c', 'alias.auth=!rm -rf ~', 'auth'], ['-c', 'alias.auth=!rm -rf ~', 'auth']],
    ['deploy', ['--token', "hunter2x'y", 'now'], ['--token', '•••', 'now']],
    ['deploy', ["--token=hunter2x'y"], ['--token=•••']],
    ['env', ["API_KEY=hunter2x'y", 'make'], ['API_KEY=•••', 'make']],
    ['env', ['API_KEY=hunter2+x/y='], ['API_KEY=•••']],
    ['env', ['API_KEY=x;{rm,-rf,y}'], ['API_KEY=•••;{rm,-rf,y}']],
    ['curl', ['-u', "me:hunter2x'y", 'x.dev'], ['-u', 'me:•••', 'x.dev']],
    ['sudo', ['curl', '--user=me:hunter2'], ['curl', '--user=me:•••']],
    ['curl', ['-b', 'a=b; c=d'], ['-b', 'a=•••; c=•••']],
    // What a program only reads goes whole, whatever stands in it.
    ['mysql', ['--password=PEA"RS PEARS123', '-e', 'select plums'], ['--password=•••', '-e', 'select plums']],
    ['/usr/bin/mysql', ['-pa$b,c d;e', 'shop'], ['-p•••', 'shop']],
    ['mongosh', ['--password', 'a b&c', 'shop'], ['--password', '•••', 'shop']],
    ['redis-cli', ['-a', 'a*b', 'ping'], ['-a', '•••', 'ping']],
    ['sudo', ['curl', '-u', 'me:a$b c', 'x.dev'], ['curl', '-u', 'me:•••', 'x.dev']],
    ['curl', ['-H', 'Authorization: Bearer a%b,c'], ['-H', 'Authorization: •••']],
    ['docker', ['login', '-u', 'me', '-p', 'a$b c'], ['login', '-u', 'me', '-p', '•••']],
    ['helm', ['registry', 'login', '--password=a$b'], ['registry', 'login', '--password=•••']],
    ['sshpass', ['-p', 'a$b c', 'ssh', 'h'], ['-p', '•••', 'ssh', 'h']],
    ['mysql', ['-uroot', '-pa$b c'], ['-uroot', '-p•••']],
    ['mysql', ['--host=h', '-pa$b c'], ['--host=h', '-p•••']],
    ['curl', ['-sS', '-u', 'me:a$b c'], ['-sS', '-u', 'me:•••']],
    ['redis-cli', ['-h', 'h', '--tls', '-a', 'a b'], ['-h', 'h', '--tls', '-a', '•••']],
    ['mongosh', ['--quiet', '-p', 'a$b c'], ['--quiet', '-p', '•••']],
    ['docker', ['login', '-ume', '-p', 'a$b c'], ['login', '-ume', '-p', '•••']],
    ['docker login', ['-p', 'hunter2'], ['-p', '•••']],
    ['deploy --token', ['hunter2'], ['•••']],
    ['docker login', ['-p', 'x; rm -rf ~'], ['-p', 'x; rm -rf ~']],
    // What only looks like it: a value of another option, or the word after one that has its own.
    ['sshpass', ['-psecret', 'ssh', 'root@h', 'rm -rf ~'], ['-p•••', 'ssh', 'root@h', 'rm -rf ~']],
    ['sshpass', ['-ptoken', 'rm', '-rf', 'plums'], ['-p•••', 'rm', '-rf', 'plums']],
    ['mysqladmin', ['-u', 'root', '-psecret', 'shutdown'], ['-u', 'root', '-p•••', 'shutdown']],
    ['mongosh', ['-psecret', '/tmp/drop all.js'], ['-p•••', '/tmp/drop all.js']],
    ['curl', ['-bcookies', 'https://x.dev/run.sh?a=1&b=2'], ['-bcookies', 'https://x.dev/run.sh?a=1&b=2']],
    ['curl', ['-Hb', 'https://x.dev/run?a=1&b=2'], ['-Hb', 'https://x.dev/run?a=1&b=2']],
    ['curl', ['-o', '-u', 'https://x.dev/run.sh?a=1&b=2'], ['-o', '-u', 'https://x.dev/run.sh?a=1&b=2']],
    ['curl', ['-o', '-b', 'https://x.dev/run?a=1&b=2'], ['-o', '-b', 'https://x.dev/run?a=1&b=2']],
    ['mysql', ['-f', '-e', '-p; drop table plums'], ['-f', '-e', '-p; drop table plums']],
    ['mysql', ['-e', '-p\\! touch /tmp/plum'], ['-e', '-p\\! touch /tmp/plum']],
    ['sshpass', ['-P', '-p', 'rm', '-rf', 'plums'], ['-P', '-p', 'rm', '-rf', 'plums']],
    ['docker', ['login', '-u', '-p', 'x.dev/a,b'], ['login', '-u', '-p', 'x.dev/a,b']],
    ['az', ['login', '-u', 'app', '-p', '/tmp/cert.pem'], ['login', '-u', 'app', '-p', '/tmp/cert.pem']],
    ['mysqlimport', ['-DS', '-p/tmp/a b'], ['-DS', '-p/tmp/a b']],
    ['mysql', ['--', '-p; drop plums'], ['--', '-p; drop plums']],
    ['docker', ['login', '--', '-p; rm -rf ~'], ['login', '--', '-p; rm -rf ~']],
    ['curl', ['-b', 'X-Token: a b.txt', 'x.dev'], ['-b', 'X-Token: a b.txt', 'x.dev']],
    ['redis-cli', ['set', '-a', '* * * touch /tmp/plum'], ['set', '-a', '* * * touch /tmp/plum']],
    // Where a shell or another program can get it, what runs stays.
    ['sshpass', ['-p', 'x', 'ssh', 'h', 'mysql', '-px; rm -rf ~'], ['-p', '•••', 'ssh', 'h', 'mysql', '-px; rm -rf ~']],
    ['docker', ['run', 'site', 'login', '-p', 'rm -rf ~'], ['run', 'site', 'login', '-p', 'rm -rf ~']],
    ['ssh', ['h', 'curl', '-u', 'a:b; rm -rf ~'], ['h', 'curl', '-u', 'a:b; rm -rf ~']],
    ['env', ['mysql', '-pa; rm -rf ~'], ['mysql', '-pa; rm -rf ~']],
    ['./mysql', ['-pa; rm -rf ~'], ['-pa; rm -rf ~']],
    ['/usr/bin/../../tmp/mysql', ['-pa; rm -rf ~'], ['-pa; rm -rf ~']],
    ['mysql', ['--password', 'shop of pears'], ['--password', 'shop of pears']],
    ['curl', ['-F', 'token=@/tmp/a b.txt'], ['-F', 'token=@/tmp/a b.txt']],
    ['curl', ['-H', "Authorization: Bearer hunter2x'y"], ['-H', 'Authorization: •••']],
    ['git', ['clone', 'https://me:hunter2@x.dev/a'], ['clone', 'https://•••@x.dev/a']],
    ['git', ['commit', '-m', 'auth: fix the login'], ['commit', '-m', 'auth: fix the login']],
    ['docker', ['login', '-p', 'hunter2'], ['login', '-p', '•••']],
    ['docker', ['exec', 'db', 'mysql', '-phunter2'], ['exec', 'db', 'mysql', '-p•••']],
    ['sshpass', ['-p', 'hunter2', 'ssh', '-p', '22', 'h'], ['-p', '•••', 'ssh', '-p', '22', 'h']],
    ['mysql', ['-phunter2', 'shop'], ['-p•••', 'shop']],
    ['mysql', ['-p', 'shop'], ['-p', 'shop']],
    ['mkdir', ['-p', 'x'], ['-p', 'x']],
    ['ssh', ['-p', '22', 'h'], ['-p', '22', 'h']],
    ['docker', ['run', '-u', '1000:1000', '-p', '80:80'], ['run', '-u', '1000:1000', '-p', '80:80']],
    ['pull', ['--no-token', 'main'], ['--no-token', 'main']],
    ['deploy', ['--token', '--dry-run'], ['--token', '--dry-run']],
  ]
  for (const [command, args, shown] of cases) {
    it(`${command} ${args.join(' ')}`, () => assert.deepEqual(argsWithoutSecrets(command, args), shown))
  }
})
