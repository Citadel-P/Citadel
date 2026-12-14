import { S3BucketLookup } from '@/api/generated/api.types';
import { createS3Spec } from './input';

export type S3Spec = ReturnType<typeof createS3Spec>;

export const providers = {
  custom: {
    label: 'Custom S3-compatible',
    description: 'Amazon S3, RustFS or a private endpoint.',
    example: 'https://s3.example.com',
    region: null,
    guidance: 'Enter the S3-compatible endpoint URL. Region is optional.',
  },
  b2: {
    label: 'Backblaze B2',
    description: 'Use the S3 endpoint shown for your bucket.',
    example: 's3.us-west-002.backblazeb2.com',
    region: null,
    guidance:
      'Use a standard application key. Select its Application Key ID for Access Key Secret and its Application Key for Secret Key Secret. The master key is unsupported.',
  },
  r2: {
    label: 'Cloudflare R2',
    description: 'Use the account S3 URL, including any jurisdiction.',
    example: 'https://<account-id>.eu.r2.cloudflarestorage.com',
    region: 'auto',
    guidance: 'Select the S3 access key ID and secret access key generated for R2. A bearer token won’t work.',
  },
  wasabi: {
    label: 'Wasabi',
    description: 'Use the regional service URL for your bucket.',
    example: 's3.eu-west-2.wasabisys.com',
    region: null,
    guidance: 'Select the Wasabi access key pair. For a regional alias, enter the bucket’s region.',
  },
  minio: {
    label: 'MinIO',
    description: 'Use the S3 API URL for your deployment.',
    example: 'https://minio.internal:9000',
    region: 'us-east-1',
    guidance:
      'Use the S3 API URL instead of the Console URL. Select a scoped access key pair and check the deployment’s configured region.',
  },
} as const;

export type Provider = keyof typeof providers;

export function hasConnection(spec: S3Spec, suggestedRegion: string | null = null) {
  return Boolean(
    spec.endpoint ||
    (spec.region && spec.region !== suggestedRegion) ||
    spec.allowInsecureHttp ||
    (spec.bucketLookup && spec.bucketLookup !== S3BucketLookup.Auto) ||
    spec.accessKeySecretId ||
    spec.secretKeySecretId ||
    spec.sessionTokenSecretId,
  );
}

export function changeProvider(spec: S3Spec, provider: Provider): S3Spec {
  return { ...createS3Spec(), bucket: spec.bucket, prefix: spec.prefix, region: providers[provider].region };
}

function parseEndpoint(provider: Provider, input: string, allowHttp: boolean) {
  if (provider === 'custom') return { endpoint: input, region: null, error: null };
  const invalid = (error: string) => ({ endpoint: input, region: providers[provider].region, error });
  const value = input.trim();
  const endpoint = (provider === 'b2' || provider === 'wasabi') && !value.includes('://') ? 'https://' + value : value;
  // Check the original path too. URL normalizes dot segments and empty query delimiters.
  const originError = 'Enter only the S3 API origin. Remove credentials, paths, query strings and fragments.';
  let url: URL;
  try {
    url = new URL(endpoint);
  } catch {
    return invalid(originError);
  }
  if (!/^https?:\/\/[^/\\@?#%\s]+\/?$/i.test(endpoint) || /:\/?$/.test(endpoint)) {
    return invalid(originError);
  }
  if (url.protocol !== 'https:' && !(provider === 'minio' && allowHttp)) {
    return invalid(
      provider === 'minio' ? 'Use HTTPS or explicitly allow insecure HTTP.' : 'Use HTTPS for this provider.',
    );
  }
  if (provider === 'minio') return { endpoint, region: providers.minio.region, error: null };
  const host = url.hostname;
  const nonstandard = () =>
    invalid('Use the provider’s S3 endpoint or choose Custom S3-compatible for other endpoints.');
  // Check the pasted authority too. URL maps some Unicode lookalikes to ASCII.
  if (url.port || !/^https?:\/\/[a-z0-9.-]+(?::443)?\/?$/i.test(endpoint)) return nonstandard();
  if (provider === 'r2') {
    if (!/^[a-z0-9][a-z0-9-]*(?:\.(?:eu|us|fedramp))?\.r2\.cloudflarestorage\.com$/.test(host)) return nonstandard();
    return { endpoint, region: providers.r2.region, error: null };
  }
  if (provider === 'b2') {
    const match = /^s3\.([a-z]{2}-[a-z]+-\d{3})\.backblazeb2\.com$/.exec(host);
    return match ? { endpoint, region: match[1], error: null } : nonstandard();
  }
  if (host === 's3.wasabisys.com') return { endpoint, region: 'us-east-1', error: null };
  const match = /^s3\.([a-z]{2}-(?:[a-z]+-)?\d+)\.wasabisys\.com$/.exec(host);
  if (!match) return nonstandard();
  return { endpoint, region: match[1].split('-').length === 3 ? match[1] : null, error: null };
}

// Saved repositories contain only S3 settings. A private endpoint can't identify MinIO.
export function storageProviderLabel(endpoint: string, fallback: string = providers.custom.label) {
  for (const provider of ['b2', 'r2', 'wasabi'] as const) {
    if (!parseEndpoint(provider, endpoint, false).error) return providers[provider].label;
  }
  return fallback;
}

export function changeEndpoint(spec: S3Spec, provider: Provider, value: string, regionEdited: boolean): S3Spec {
  const { endpoint, region } = parseEndpoint(provider, value, !!spec.allowInsecureHttp);
  return { ...spec, endpoint, region: regionEdited || provider === 'custom' ? spec.region : region };
}

export function connectionFeedback(provider: Provider, spec: S3Spec) {
  const { error, region } = parseEndpoint(provider, spec.endpoint ?? '', !!spec.allowInsecureHttp);
  const mismatch = !error && region && provider !== 'minio' && spec.region?.trim() && spec.region.trim() !== region;
  return {
    endpointError: error,
    regionError: provider !== 'custom' && !spec.region?.trim() ? 'Enter the bucket’s region.' : null,
    warning: mismatch ? `This endpoint uses region ${region}. Check your override before saving.` : null,
  };
}
