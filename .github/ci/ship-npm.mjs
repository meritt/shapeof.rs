import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { setTimeout } from 'node:timers/promises';

const registry = 'https://npm.pkg.github.com';
const name = '@meritt/shapeof-wasm';
const version = process.env.TAG.slice(1);
const archive = `./shapeof-${process.env.TAG}-npm.tgz`;
const integrity = 'sha512-' + createHash('sha512').update(readFileSync(archive)).digest('base64');

async function publishedIntegrity() {
  const response = await fetch(`${registry}/${name.replaceAll('/', '%2f')}`, {
    headers: { Authorization: `Bearer ${process.env.GH_TOKEN}` },
    redirect: 'error',
    signal: AbortSignal.timeout(30_000),
  });
  if (response.status === 404) return undefined;
  if (!response.ok) throw new Error(`GitHub Packages returned HTTP ${response.status}`);
  const metadata = await response.json();
  const versions = metadata.versions;
  if (metadata.name !== name || !versions || typeof versions !== 'object' || Array.isArray(versions)) {
    throw new Error('Invalid registry metadata');
  }
  if (!Object.hasOwn(versions, version)) return undefined;
  const entry = versions[version];
  if (entry?.version !== version || typeof entry.dist?.integrity !== 'string') {
    throw new Error('Incomplete published version metadata');
  }
  return entry.dist.integrity;
}

let recorded = await publishedIntegrity();
if (recorded === undefined) {
  execFileSync('npm', ['whoami', '--registry', registry], { stdio: 'inherit' });
  execFileSync('npm', ['publish', archive, '--ignore-scripts', '--registry', registry], { stdio: 'inherit' });
  for (let attempt = 0; attempt < 10 && recorded === undefined; attempt += 1) {
    if (attempt > 0) await setTimeout(2_000);
    recorded = await publishedIntegrity();
  }
}
if (recorded === undefined) throw new Error('GitHub Packages does not list the published version yet, rerun the job');
if (recorded !== integrity) throw new Error('Registry integrity differs from the immutable release archive');
