import type { InstanceSecurityView, PlatformView } from '@/api/generated/api.types';

const transportGuide = 'https://docs.citadelplane.com/operations/tls-and-secure-agent-transport/';

type SecurityCheck = {
  title: string;
  status: 'Review' | 'Unknown' | 'TLS' | 'HTTPS' | 'Required' | 'Information';
  label?: string;
  summary: string;
  guidance: string;
  guide: string;
  showRuntimeLink?: boolean;
  platforms?: PlatformView[];
  pools?: string[];
};

function databaseCheck({ databaseSslMode: mode, databaseBackend: backend }: InstanceSecurityView): SecurityCheck {
  const database = {
    title: 'PostgreSQL',
    guide: 'https://docs.citadelplane.com/reference/environment-variables/#database-and-persistent-paths',
  };
  if (mode !== 'verify-full') {
    return {
      ...database,
      status: 'Review',
      label: mode === 'disable' ? 'TLS disabled' : 'Hostname unverified',
      summary: mode === 'disable' ? 'Core connects without TLS.' : 'Core does not verify the server name.',
      guidance:
        'For an external database, set sslmode=verify-full in CITADEL_DATABASE_URL. Use a matching hostname and trusted CA before restarting Core. The bundled database can stay on its private network.',
    };
  }
  if (!backend) {
    return {
      ...database,
      status: 'Unknown',
      summary: 'Full verification is configured. No backend sample is available.',
      guidance: 'If the sample stays unavailable, check access to pg_stat_ssl for the current PostgreSQL session.',
    };
  }
  return {
    ...database,
    status: backend.encrypted ? 'TLS' : 'Review',
    label: backend.encrypted ? 'TLS verified' : 'No TLS',
    summary: backend.encrypted
      ? 'Core verifies the server name. PostgreSQL reports TLS.'
      : 'PostgreSQL reports a connection without TLS.',
    guidance:
      'Core verifies its endpoint. If a pooler or proxy sits between Core and PostgreSQL, check its connection to the database separately.',
  };
}

function apiCheck({ configuration, ingress }: InstanceSecurityView): SecurityCheck {
  const title = 'API connection';
  if (!configuration.apiHttps || ingress?.kind === 'Cleartext') {
    return {
      title,
      status: 'Review',
      label: 'HTTP',
      summary: !configuration.apiHttps ? 'The public API URL uses HTTP.' : 'This request reached Core over HTTP.',
      guidance:
        'Before exposing Core outside a trusted network, configure HTTPS at a reverse proxy or on Core. Check the public URL and sign-in redirects when you change it.',
      guide: transportGuide + '#plan-an-https-change',
    };
  }
  if (ingress?.kind === 'Tls') {
    return {
      title,
      status: 'TLS',
      label: 'HTTPS',
      summary:
        [ingress.version, ingress.keyExchange].filter(Boolean).join(' · ') || 'Core received this request over TLS.',
      guidance:
        'This handshake covers the connection to Core. If a proxy opens a second TLS connection, check the client-facing handshake at the proxy.',
      guide: transportGuide + '#direct-core-tls',
    };
  }
  const proxy = ingress?.kind === 'ReverseProxy';
  return {
    title,
    status: 'Unknown',
    summary: proxy
      ? 'Core cannot see the public TLS handshake at the proxy.'
      : 'No listener details are available for this request.',
    guidance: proxy
      ? 'Check the certificate at the public endpoint. Keep the cleartext connection from the trusted proxy to Core on a private network.'
      : 'Verify HTTPS at the endpoint that accepts client connections.',
    guide: transportGuide + (proxy ? '#recommended-reverse-proxy' : '#before-you-start'),
  };
}

type OnlineAgents = { direct: PlatformView[]; edge: PlatformView[]; edgePools: string[] };

export function securityChecks(snapshot: InstanceSecurityView, agents: OnlineAgents): SecurityCheck[] {
  const { configuration, requireDirectAgentHttps } = snapshot;
  const { edgeHttps, externalEncryptionKey, externalSigningKey } = configuration;
  const checks = [databaseCheck(snapshot), apiCheck(snapshot)];
  if (agents.direct.length) {
    checks.push({
      title: 'Direct Agents',
      platforms: agents.direct,
      showRuntimeLink: !requireDirectAgentHttps,
      status: requireDirectAgentHttps ? 'Required' : 'Review',
      label: requireDirectAgentHttps ? 'HTTPS required' : 'HTTP allowed',
      summary: platformCount(agents.direct.length),
      guidance: requireDirectAgentHttps
        ? 'Core requires HTTPS for Direct Agents and inbound Build Pool Agents. Check each Agent’s address and certificate separately.'
        : 'Move all Direct Agents and inbound Build Pool Agents to HTTPS before enabling Require HTTPS for Direct Agents. Restart Core to apply the policy.',
      guide: transportGuide + '#secure-a-regular-agent',
    });
  }
  if (agents.edge.length || agents.edgePools.length) {
    checks.push({
      title: 'Edge Agent endpoint',
      platforms: agents.edge,
      pools: agents.edgePools,
      status: edgeHttps ? 'HTTPS' : 'Review',
      label: edgeHttps ? 'HTTPS URL' : 'HTTP URL',
      summary: [
        agents.edge.length && platformCount(agents.edge.length),
        agents.edgePools.length &&
          (agents.edgePools.length === 1
            ? '1 connected Build Pool'
            : agents.edgePools.length + ' connected Build Pools'),
      ]
        .filter(Boolean)
        .join(' · '),
      guidance: edgeHttps
        ? 'A proxy may terminate TLS before the connection reaches Core. Check the public certificate and the URL used by each Agent.'
        : 'Configure HTTPS for Edge traffic across untrusted networks and check the URL used by each Agent.',
      guide: transportGuide + '#secure-an-edge-agent',
    });
  }
  const mixed = externalEncryptionKey !== externalSigningKey;
  checks.push({
    title: 'Encryption and signing keys',
    status: 'Information',
    label: mixed ? 'Mixed sources' : externalEncryptionKey ? 'Environment' : 'Data directory',
    summary: mixed
      ? externalEncryptionKey
        ? 'Encryption key in the environment, signing key in the data directory.'
        : 'Encryption key in the data directory, signing key in the environment.'
      : externalEncryptionKey
        ? 'Back up both keys separately from the data volume.'
        : 'Keep both keys with your data volume backup.',
    guidance:
      'Preserve the original encryption and JWT signing keys for recovery. Back up external values separately from the data volume and rehearse a restore.',
    guide: 'https://docs.citadelplane.com/operations/control-plane-recovery/#required-inputs',
  });
  return checks.sort((a, b) => Number(b.status === 'Review') - Number(a.status === 'Review'));
}

function platformCount(count: number) {
  return count === 1 ? '1 online Platform' : count + ' online Platforms';
}
