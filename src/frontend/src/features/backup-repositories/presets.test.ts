import { S3BucketLookup } from '@/api/generated/api.types';
import { createS3Spec, toCreateInput } from './input';
import {
  changeEndpoint,
  changeProvider,
  connectionFeedback,
  hasConnection,
  storageProviderLabel,
  type Provider,
} from './presets';

it.each([
  ['https://s3.us-east-005.backblazeb2.com', 'Backblaze B2'],
  ['https://account.eu.r2.cloudflarestorage.com/', 'Cloudflare R2'],
  ['https://s3.eu-west-2.wasabisys.com', 'Wasabi'],
  ['https://minio.internal:9000', 'Custom S3-compatible'],
  ['https://s3.us-east-005.backblazeb2.com.example.org', 'Custom S3-compatible'],
  ['https://user@s3.us-east-005.backblazeb2.com', 'Custom S3-compatible'],
])('identifies the storage provider from %s for display', (endpoint, label) => {
  expect(storageProviderLabel(endpoint)).toBe(label);
});

it.each([
  ['b2', 's3.us-west-002.backblazeb2.com', 'us-west-002'],
  ['b2', 'https://s3.eu-central-003.backblazeb2.com/', 'eu-central-003'],
  ['wasabi', 's3.eu-west-2.wasabisys.com', 'eu-west-2'],
  ['wasabi', 's3.wasabisys.com', 'us-east-1'],
  ['r2', 'https://my-account.eu.r2.cloudflarestorage.com', 'auto'],
  ['r2', 'https://account.us.r2.cloudflarestorage.com', 'auto'],
  ['r2', 'https://account.fedramp.r2.cloudflarestorage.com', 'auto'],
  ['r2', 'https://account.r2.cloudflarestorage.com/', 'auto'],
  ['minio', 'https://minio.internal:9000', 'us-east-1'],
] as const)('maps %s endpoint %s into ordinary S3 fields', (provider, input, region) => {
  const spec = changeEndpoint(changeProvider(createS3Spec(), provider), provider, input, false);
  expect(connectionFeedback(provider, spec)).toEqual({ endpointError: null, regionError: null, warning: null });
  expect(toCreateInput({ spec, name: 'test', passwordSecretId: 'password' }).spec).toEqual({
    ...createS3Spec(),
    endpoint: input.startsWith('https://') ? input : 'https://' + input,
    region,
  });
});

it.each([
  ['b2', 's3.us-west-002.backblazeb2.com.example.org'],
  ['b2', 's3.us-west-002.backblazeb2。com'],
  ['wasabi', 'https://s3.wasabisys.com:'],
  ['minio', 'https://minio.internal:/'],
  ['b2', 'http://s3.us-west-002.backblazeb2.com'],
  ['b2', 'https://bucket.s3.us-west-002.backblazeb2.com'],
  ['b2', 'https://s3.us-west-002.backblazeb2.com:9000'],
  ['wasabi', 's3.eu-west-2.wasabisys.com/bucket'],
  ['wasabi', 's3.wasabisys.com?'],
  ['wasabi', 's3.wasabisys.com#fragment'],
  ['r2', 'https://key:secret@account.r2.cloudflarestorage.com'],
  ['r2', 'https://account.eu.r2.cloudflarestorage.com.example.org'],
  ['r2', 'https://bucket.account.r2.cloudflarestorage.com'],
  ['minio', 'https://minio:9000/bucket/..'],
  ['minio', 'https://minio:9000//'],
  ['minio', 'https://minio:9000/?token=value'],
  ['minio', 'https://minio:9000/#'],
  ['minio', 'https://user@minio:9000'],
  ['minio', 'minio:9000'],
  ['minio', 'http://minio:9000'],
] as const)('rejects invalid %s origins like %s', (provider, endpoint) => {
  expect(connectionFeedback(provider, { ...createS3Spec(), endpoint }).endpointError).toBeTruthy();
});

it('allows opted-in MinIO HTTP, never hosted HTTP, and leaves Custom alone', () => {
  const spec = { ...createS3Spec(), allowInsecureHttp: true, endpoint: 'http://minio:9000', region: 'local' };
  expect(connectionFeedback('minio', spec).endpointError).toBeNull();
  expect(
    connectionFeedback('b2', { ...spec, endpoint: 'http://s3.us-west-002.backblazeb2.com' }).endpointError,
  ).toBeTruthy();
  expect(changeEndpoint(spec, 'custom', 'http://private:9000/s3', false)).toEqual({
    ...spec,
    endpoint: 'http://private:9000/s3',
  });
});

it('ignores only the current region suggestion when checking for connection settings', () => {
  const spec = changeProvider(createS3Spec(), 'r2');
  expect(hasConnection(spec, 'auto')).toBe(false);
  expect(hasConnection(spec)).toBe(true);
  expect(hasConnection({ ...spec, region: 'private' }, 'auto')).toBe(true);
  expect(hasConnection({ ...spec, accessKeySecretId: 'key' }, 'auto')).toBe(true);
});

it('clears only connection fields, even when starting with custom overrides', () => {
  const spec = {
    ...createS3Spec(),
    bucket: 'keep',
    prefix: 'prod',
    accessKeySecretId: 'a',
    secretKeySecretId: 'b',
    sessionTokenSecretId: 'c',
    bucketLookup: S3BucketLookup.Dns,
    allowInsecureHttp: true,
    region: 'local',
    endpoint: 'http://minio:9000',
  };
  expect(hasConnection(spec)).toBe(true);
  for (const provider of ['r2', 'custom'] as Provider[]) {
    expect(changeProvider(spec, provider)).toEqual({
      ...createS3Spec(),
      bucket: 'keep',
      prefix: 'prod',
      region: provider === 'r2' ? 'auto' : null,
    });
  }
});

it('replaces untouched Wasabi suggestions and requests the region for an alias', () => {
  const initial = changeEndpoint(createS3Spec(), 'wasabi', 's3.wasabisys.com', false);
  const updated = changeEndpoint(initial, 'wasabi', 's3.eu-west-2.wasabisys.com', false);
  expect(updated.region).toBe('eu-west-2');
  const alias = changeEndpoint(updated, 'wasabi', 's3.fr-1.wasabisys.com', false);
  expect(alias.region).toBeNull();
  expect(connectionFeedback('wasabi', alias).regionError).toBeTruthy();
  expect(connectionFeedback('wasabi', { ...alias, region: 'eu-west-2' })).toEqual({
    endpointError: null,
    regionError: null,
    warning: null,
  });
});
