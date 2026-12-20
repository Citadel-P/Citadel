import type { InstanceSecurityView, PlatformView } from '@/api/generated/api.types';

const transportGuide = 'https://docs.citadelplane.com/operations/tls-and-secure-agent-transport/';

type SecurityCheck = {
  title: string;
  status: 'Review' | 'Unknown' | 'TLS' | 'HTTPS' | 'Required' | 'Information';
  summary: string;
  guidance: string;
  guide: string;
  showRuntimeLink?: boolean;
  platforms?: PlatformView[];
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
    summary: backend.encrypted
      ? 'Full verification is configured. PostgreSQL reports TLS.'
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
      summary: [ingress.version, ingress.keyExchange].filter(Boolean).join(' · '),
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

export type OnlineAgents = { direct: PlatformView[]; edge: PlatformView[] };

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
      summary: requireDirectAgentHttps
        ? 'Core requires HTTPS for Direct Agents.'
        : 'Core permits HTTP for Direct Agents.',
      guidance: requireDirectAgentHttps
        ? 'Check the address and certificate for each Agent. The policy alone cannot confirm the handshake.'
        : 'Signed requests over HTTP remain readable in transit. Move all Direct Agents and inbound Build Pool Agents to HTTPS before enabling Require HTTPS for Direct Agents. Restart Core to apply the policy.',
      guide: transportGuide + '#secure-a-regular-agent',
    });
  }
  if (agents.edge.length) {
    checks.push({
      title: 'Edge Agent endpoint',
      platforms: agents.edge,
      status: edgeHttps ? 'HTTPS' : 'Review',
      summary: edgeHttps ? 'The advertised Edge URL uses HTTPS.' : 'The advertised Edge URL uses HTTP.',
      guidance: edgeHttps
        ? 'Check the platform’s Security tab for its current session. A proxy may terminate TLS before the connection reaches Core.'
        : 'Use HTTPS for Edge traffic across untrusted networks. Configure TLS on Core or the proxy, then check the advertised URL and the URL used by each Agent.',
      guide: transportGuide + '#secure-an-edge-agent',
    });
  }
  checks.push({
    title: 'Encryption and signing keys',
    status: 'Information',
    summary:
      externalEncryptionKey !== externalSigningKey
        ? 'Core loads keys from the environment and data directory.'
        : externalEncryptionKey
          ? 'Core loads both keys from the environment.'
          : 'Core loads both keys from the data directory.',
    guidance:
      'Preserve the original encryption and JWT signing keys for recovery. Back up external values separately from the data volume and rehearse a restore.',
    guide: 'https://docs.citadelplane.com/operations/control-plane-recovery/#required-inputs',
  });
  return checks.sort((a, b) => Number(b.status === 'Review') - Number(a.status === 'Review'));
}
