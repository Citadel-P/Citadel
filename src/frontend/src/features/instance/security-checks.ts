import type { InstanceSecurityView, PlatformView } from '@/api/generated/api.types';
import { agentEndpointScheme } from '@/components/custom/agent-authentication';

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
      summary:
        mode === 'disable'
          ? 'Core connects without TLS. Check that the database network is private.'
          : 'Core does not verify the server name.',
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
  if (proxy && ingress.httpsReported) {
    return {
      title,
      status: 'HTTPS',
      label: 'HTTPS via proxy',
      summary: 'The trusted proxy reports HTTPS for this request.',
      guidance:
        'Check the public certificate and TLS key exchange at the proxy. Keep the cleartext connection from the proxy to Core on a private network.',
      guide: transportGuide + '#recommended-reverse-proxy',
    };
  }
  return {
    title,
    status: 'Unknown',
    summary: proxy
      ? 'Core received no trusted HTTPS report for this request.'
      : 'No listener details are available for this request.',
    guidance: proxy
      ? 'Check the trusted proxy and its X-Forwarded-For and X-Forwarded-Proto headers. Keep the cleartext connection to Core on a private network.'
      : 'Verify HTTPS at the endpoint that accepts client connections.',
    guide: transportGuide + (proxy ? '#recommended-reverse-proxy' : '#before-you-start'),
  };
}

type OnlineAgents = { direct: PlatformView[]; edge: PlatformView[]; edgePools: string[] };

export function securityChecks(snapshot: InstanceSecurityView, agents: OnlineAgents): SecurityCheck[] {
  const { configuration, requireDirectAgentHttps } = snapshot;
  const { edgeHttps, externalEncryptionKey, externalSigningKey, customAgentSigningKey } = configuration;
  const checks = [databaseCheck(snapshot), apiCheck(snapshot)];
  if (agents.direct.length) {
    const schemes = agents.direct.map((agent) => agentEndpointScheme(agent.address));
    const http = schemes.filter((scheme) => scheme === 'HTTP').length;
    const https = schemes.filter((scheme) => scheme === 'HTTPS').length;
    const unknown = schemes.length - http - https;
    checks.push({
      title: 'Direct Agents',
      platforms: agents.direct,
      showRuntimeLink: !requireDirectAgentHttps,
      status: requireDirectAgentHttps ? 'Required' : 'Review',
      label: requireDirectAgentHttps ? 'HTTPS required' : 'HTTPS optional',
      summary: [
        platformCount(agents.direct.length),
        http && (http === 1 ? '1 HTTP URL' : http + ' HTTP URLs'),
        https && (https === 1 ? '1 HTTPS URL' : https + ' HTTPS URLs'),
        unknown && (unknown === 1 ? '1 unknown scheme' : unknown + ' unknown schemes'),
      ]
        .filter(Boolean)
        .join(' · '),
      guidance: requireDirectAgentHttps
        ? 'Core requires HTTPS for Direct Agents and inbound Build Pool Agents. Check each Agent’s address and certificate separately.'
        : 'This policy allows HTTP even if every Agent uses HTTPS. Move all Direct Agents and inbound Build Pool Agents to HTTPS before enabling Require HTTPS for Direct Agents. Restart Core to apply the policy.',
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
  const externalKeys = [externalEncryptionKey, externalSigningKey, customAgentSigningKey].filter(Boolean).length;
  checks.push({
    title: 'Cryptographic keys',
    status: 'Information',
    label: externalKeys === 0 ? 'Citadel-managed' : externalKeys === 3 ? 'Externally supplied' : 'Mixed sources',
    summary: 'Secret encryption, JWT signing and hybrid Agent signing (PQC).',
    guidance:
      externalKeys === 0
        ? 'Core stores all three keys in its data directory. Preserve that directory with your database backup and test recovery.'
        : 'Check Key sources in Technical details. Preserve the data directory and back up any environment keys and custom signing file separately.',
    guide: 'https://docs.citadelplane.com/operations/control-plane-recovery/#required-inputs',
  });
  return checks.sort((a, b) => Number(b.status === 'Review') - Number(a.status === 'Review'));
}

function platformCount(count: number) {
  return count === 1 ? '1 online Platform' : count + ' online Platforms';
}
