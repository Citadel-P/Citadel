#!/usr/bin/env node
// Linux, local Docker and Node 24+. All setup and writes target a fresh fixture.
import { strict as assert } from 'node:assert';
import { execFileSync } from 'node:child_process';
import { createHash, randomBytes, randomUUID } from 'node:crypto';
import { readFileSync, realpathSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';

const postgres = 'postgres@sha256:cac45fb483caee3668946088a1c0532db89d5285c28dbfeac889b4068296e06f';
const runtime = 'debian@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979';
const binary = realpathSync(process.argv[2] ?? 'target/release/citadel-server');
const sha256 = createHash('sha256').update(readFileSync(binary)).digest('hex');
const password = randomBytes(24).toString('hex');
const ticksPerSecond = Number(execFileSync('getconf', ['CLK_TCK']));
let database, core, base, token, pid;
let frames = 0, bytes = 0;
const measurements = [];

function docker(...args) {
  return execFileSync('docker', args, {
    encoding: 'utf8',
    env: { ...process.env, POSTGRES_PASSWORD: password,
      CITADEL_DATABASE_URL: `postgres://postgres:${password}@127.0.0.1:5432/postgres` },
  }).trim();
}

function sql(query) {
  return docker('exec', database, 'psql', '-XAt', '-v', 'ON_ERROR_STOP=1', '-U', 'postgres', '-c', query);
}

function cleanup() {
  for (const id of [core, database]) {
    if (!id) continue;
    try {
      docker('rm', '-fv', id);
    } catch {
      console.error('Could not remove disposable container', id);
      process.exitCode = 1;
    }
  }
}

async function start() {
  // Share the database network namespace. Only the API has a published port.
  database = docker('run', '-d', '--tmpfs', '/var/lib/postgresql', '-e', 'POSTGRES_PASSWORD',
    '-p', '127.0.0.1::58049', postgres, '-c', 'listen_addresses=127.0.0.1',
    '-c', 'shared_preload_libraries=pg_stat_statements', '-c', 'pg_stat_statements.track_planning=on');
  const address = docker('port', database, '58049/tcp');
  assert.match(address, /^127\.0\.0\.1:\d+$/);
  base = 'http://' + address;
  for (let i = 0; ; i++) {
    try {
      docker('exec', database, 'pg_isready', '-h', '127.0.0.1', '-U', 'postgres');
      break;
    } catch (error) {
      if (i >= 80) throw error;
      await sleep(250);
    }
  }
  sql('CREATE EXTENSION pg_stat_statements');
  core = docker('run', '-d', '--network', 'container:' + database, '--user', '65534:65534',
    '--workdir', '/tmp', '-v', binary + ':/core:ro',
    '-v', '/etc/ssl/certs/ca-certificates.crt:/etc/ssl/certs/ca-certificates.crt:ro',
    '-e', 'CITADEL_DATABASE_URL', '-e', 'CITADEL_DATA_ROOT=/tmp/state',
    // Keep the 13 catalog sweeps below this disposable instance's request budget.
    '-e', 'CITADEL_HTTP_REQUESTS_PER_MINUTE=1200',
    '-e', 'CITADEL_TRANSPORT_MODE=Disabled', '-e', 'CITADEL_HTTP_LISTEN_PORT=58049',
    '-e', 'CITADEL_DOCKER_SOCKET=/tmp/no-docker.sock', '-e', 'CITADEL_DATABASE_MAX_CONNECTIONS=5',
    '-e', 'HOME=/tmp', '-e', 'MALLOC_MMAP_THRESHOLD_=131072', runtime, '/core', 'serve');
  for (let i = 0; ; i++) {
    const response = await fetch(base + '/health', { signal: AbortSignal.timeout(1000) }).catch(() => null);
    if (response?.ok) break;
    if (i >= 80 || docker('inspect', '-f', '{{.State.Running}}', core) !== 'true') {
      throw Error('Disposable Core failed to start');
    }
    await sleep(250);
  }
  pid = docker('inspect', '-f', '{{.State.Pid}}', core);
  const admin = await api('/api/v1/setup/initialize', {
    name: 'perf', email: 'perf@example.test', password: randomBytes(18).toString('hex') + 'Z!1x',
  });
  assert.ok(admin.accessToken);
  token = admin.accessToken;
}

async function api(path, body) {
  const response = await fetch(base + path, {
    method: body ? 'POST' : 'GET', signal: AbortSignal.timeout(10000),
    headers: { ...(token ? { authorization: 'Bearer ' + token } : {}), 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!response.ok) throw Error(`${path} returned ${response.status}`);
  return response.json();
}

function cpuTicks() {
  const fields = readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ');
  return Number(fields[11]) + Number(fields[12]);
}

async function measure(name, work) {
  // Reset only the private cluster. Keep raw SQL and application payloads out of results.
  sql('SELECT pg_stat_statements_reset()');
  frames = bytes = 0;
  const cpu = cpuTicks();
  const start = performance.now();
  const times = (await work()) ?? [];
  const elapsedMs = performance.now() - start;
  const cpuMs = (cpuTicks() - cpu) * 1000 / ticksPerSecond;
  const statements = JSON.parse(sql(`
    SELECT coalesce(json_agg(s), '[]') FROM (
      SELECT queryid::text, calls, rows, plans, round(total_plan_time::numeric, 3) AS plan_ms,
             round(total_exec_time::numeric, 3) AS exec_ms
      FROM pg_stat_statements WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
        AND query NOT LIKE '%pg_stat_statements%' ORDER BY calls DESC, total_exec_time DESC
    ) s`));
  times.sort((a, b) => a - b);
  const percentile = p => times[Math.ceil(times.length * p) - 1];
  measurements.push({ name, elapsedMs, cpuMs, frames, bytes, samples: times.length,
    p50Ms: percentile(.50), p95Ms: percentile(.95), statements });
}

async function repeat(n, operation) {
  const elapsed = [];
  for (let i = 0; i < n; i++) {
    const start = performance.now();
    await operation(i);
    elapsed.push(performance.now() - start);
  }
  return elapsed;
}

async function subscribe(ids) {
  const socket = new WebSocket(base.replace('http:', 'ws:') + '/api/v1/realtime');
  const subscriptionId = randomUUID();
  const pending = new Set(ids);
  const send = msg => socket.send(JSON.stringify({ protocolVersion: 1, ...msg }));
  let expectedName, finish, fail;
  function wait(name) {
    return new Promise((resolve, reject) => {
      expectedName = name;
      const timer = setTimeout(() => reject(Error('Missing registry event')), 5000);
      finish = () => { clearTimeout(timer); resolve(); };
      fail = () => { clearTimeout(timer); reject(Error('Subscription failed')); };
    });
  }
  socket.onopen = () => send({ kind: 'subscribe', clientMode: 'groups', accessToken: token });
  socket.onclose = () => fail();
  socket.onmessage = ({ data }) => {
    const msg = JSON.parse(data);
    if (msg.error) return fail();
    if (msg.kind === 'subscribed') {
      send({ kind: 'invoke', invocationId: '1', target: 'JoinGroup',
        arguments: [{ group: 'registries', subscriptionId }] });
    }
    if (msg.target !== 'RegistryInfoUpdated' || msg.subscriptionId !== subscriptionId) return;
    const row = msg.arguments[0];
    frames++;
    bytes += Buffer.byteLength(data);
    if (pending.size) {
      pending.delete(row.id);
      if (!pending.size) finish();
    } else if (row.id === ids[0] && row.name === expectedName) {
      finish();
    }
  };
  await wait();
  return { socket, wait };
}

async function run() {
  await start();
  await sleep(1200);
  await measure('idle', () => sleep(30000));
  const read = async (path, name = path) => {
    await api(path);
    await measure(name, () => repeat(48, () => api(path)));
  };
  for (const path of [
    'tags', 'platforms', 'deployments', 'stacks', 'swarmServices', 'scripts', 'buildProjects',
    'buildAgentPools', 'backupRepositories', 'backupPolicies', 'gitRepositories', 'credentials', 'registries',
  ]) await read('/api/v1/' + path);
  const ids = [];
  await repeat(24, async i => {
    const registry = await api('/api/v1/registries', {
      name: 'reg-' + i, registryHost: `reg-${i}.example.test`, status: 'Active',
      configuration: { $type: 'Custom' }, authentication: { kind: 'Anonymous' },
    });
    ids.push(registry.id);
  });
  const catalog = await api('/api/v1/registries');
  assert.equal(catalog.registries.length, 25);
  ids.push(catalog.registries.find(row => !ids.includes(row.id)).id);
  await read('/api/v1/registries', 'catalog-25');
  for (const count of [1, 8]) {
    let clients;
    await measure('join-' + count, async () => {
      clients = await Promise.all(Array.from({ length: count }, () => subscribe(ids)));
    });
    // The renamed row sorts last even on builds that emit the entire catalog.
    await measure('rename-' + count, () => repeat(12, async i => {
      const name = `zz-${count}-${i}`;
      await Promise.all([...clients.map(client => client.wait(name)),
        api('/api/v1/registries/rename', { id: ids[0], name })]);
    }));
    for (const client of clients) client.socket.close();
  }
  console.log(JSON.stringify({ sha256, ticksPerSecond, measurements }, null, 2));
}

process.once('exit', cleanup);
process.once('SIGINT', () => process.exit(130));
process.once('SIGTERM', () => process.exit(143));
await run();
