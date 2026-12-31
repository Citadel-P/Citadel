import { Cable } from 'lucide-react';
import { PlatformConnectorType, PlatformStatus, type PlatformView } from '@/api/generated/api.types';
import {
  agentEndpointScheme,
  edgeSignatureAlgorithms,
  hybridSignatureAlgorithms,
  useAgentStatusInterrupted,
} from '@/components/custom/agent-authentication';
import { DetailSection } from '@/components/custom/resource-detail';
import { IngressFacts, SecurityFact } from '@/components/custom/transport-security';
import { isPlatformPaused } from '@/lib/resource-capabilities';
import { useRead } from '@/lib/hooks';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';

function AgentAuthentication({ algorithms, source }: { algorithms: string; source: 'Configured' | 'Verified' }) {
  return (
    <>
      <SecurityFact label="Authentication" value="Hybrid (PQC)" source={source} />
      <SecurityFact label="Signature algorithms" value={algorithms} source={null} />
    </>
  );
}

export function PlatformTransport({ platform }: { platform: PlatformView }) {
  const { connectorType, address } = platform;
  if (connectorType === PlatformConnectorType.EdgeAgent) {
    return platform.status === PlatformStatus.Online ? (
      <EdgeTransport id={platform.id} />
    ) : (
      <DetailSection title="Edge Agent connection" icon={Cable}>
        <dl>
          <SecurityFact label="Connection to Core" />
        </dl>
        <p className="text-xs text-muted-foreground">
          {isPlatformPaused(platform.status)
            ? 'Monitoring is paused. The Edge Agent can stay connected.'
            : 'The platform is offline. Previous sessions do not describe the current connection.'}
        </p>
      </DetailSection>
    );
  }
  if (connectorType === PlatformConnectorType.Local) return null;
  if (connectorType !== PlatformConnectorType.Agent)
    return (
      <DetailSection title="Platform connection" icon={Cable}>
        <dl>
          <SecurityFact label="Connector" />
        </dl>
      </DetailSection>
    );
  const scheme = agentEndpointScheme(address);
  return (
    <DetailSection title="Direct Agent connection" icon={Cable}>
      <dl className="divide-y">
        <SecurityFact label="Endpoint" value={scheme} warning={scheme === 'HTTP'} />
        <AgentAuthentication algorithms={hybridSignatureAlgorithms} source="Configured" />
        {scheme === 'HTTPS' && <SecurityFact label="Key exchange" />}
      </dl>
      <p className="text-xs text-muted-foreground">
        {scheme === 'HTTP'
          ? 'Signed requests do not encrypt HTTP traffic.'
          : 'Agent Setup shows the negotiated key exchange for active bound sessions.'}
      </p>
    </DetailSection>
  );
}

// Share the policy query. Remounting after an offline interval needs a fresh session snapshot.
function EdgeTransport({ id }: { id: string }) {
  const query = useRead('getPlatformSecurity', { id }, { refetchOnMount: 'always' });
  const interrupted = useAgentStatusInterrupted('platforms') || query.isPaused;
  const format = useProfileDateTimeFormatter();
  const session = !interrupted && query.isSuccess && !query.isFetching ? query.data.data.edgeConnection : undefined;
  const algorithms = edgeSignatureAlgorithms(session?.protocolVersion);
  return (
    <DetailSection
      title="Edge Agent connection"
      icon={Cable}
      description={query.isFetching ? 'Checking session…' : undefined}>
      <dl className="divide-y">
        {algorithms && <AgentAuthentication algorithms={algorithms} source="Verified" />}
        {session?.protocolVersion != null && (
          <SecurityFact label="Protocol" value={`v${session.protocolVersion}`} source={null} />
        )}
        <IngressFacts transport={session?.transport} client="Agent" />
        {session && (
          <SecurityFact label="Authenticated since" value={format(session.connectedAt, 'exact')} source={null} />
        )}
      </dl>
      {session?.transport.kind === 'ReverseProxy' && session.transport.httpsReported && (
        <p className="text-xs text-muted-foreground">
          The proxy terminates TLS. Check its handshake logs for the key exchange with the Agent.
        </p>
      )}
      {session?.transport.kind === 'Cleartext' && (
        <p className="text-xs text-muted-foreground">Agent signatures verify identity but do not encrypt traffic.</p>
      )}
      {!session && !query.isFetching && (
        <p className="text-xs text-muted-foreground">
          {interrupted
            ? 'Waiting for live Platform updates to resume.'
            : 'No transport evidence is available for this session on the responding Core.'}
        </p>
      )}
    </DetailSection>
  );
}
