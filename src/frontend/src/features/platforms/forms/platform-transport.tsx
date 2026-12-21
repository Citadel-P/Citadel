import { Cable } from 'lucide-react';
import { PlatformConnectorType, PlatformStatus, type PlatformView } from '@/api/generated/api.types';
import { DetailSection } from '@/components/custom/resource-detail';
import { IngressFacts, SecurityFact } from '@/components/custom/transport-security';
import { useRead } from '@/lib/hooks';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';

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
          The platform is offline. Previous sessions do not describe the current connection.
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
  const scheme = /^https:\/\//i.test(address) ? 'HTTPS' : /^http:\/\//i.test(address) ? 'HTTP' : null;
  return (
    <DetailSection title="Direct Agent connection" icon={Cable}>
      <dl className="divide-y">
        <SecurityFact label="Endpoint" value={scheme} warning={scheme === 'HTTP'} />
        <SecurityFact label="Request signing" value="Ed25519 + ML-DSA-44" />
        {scheme === 'HTTPS' && <SecurityFact label="Key exchange" />}
      </dl>
      <p className="text-xs text-muted-foreground">
        {scheme === 'HTTP'
          ? 'Signed requests do not encrypt HTTP traffic.'
          : 'Core does not report the negotiated key exchange or how a proxy connects to the Agent.'}
      </p>
    </DetailSection>
  );
}

// Share the policy query. Remounting after an offline interval needs a fresh session snapshot.
function EdgeTransport({ id }: { id: string }) {
  const query = useRead('getPlatformSecurity', { id }, { refetchOnMount: 'always' });
  const format = useProfileDateTimeFormatter();
  const session = query.isSuccess && !query.isFetching ? query.data.data.edgeConnection : undefined;
  return (
    <DetailSection
      title="Edge Agent connection"
      icon={Cable}
      description={query.isFetching ? 'Checking session…' : undefined}>
      <dl className="divide-y">
        <IngressFacts transport={session?.transport} label="Connection to Core" />
        {session && (
          <SecurityFact label="Authenticated since" value={format(session.connectedAt, 'exact')} source="Observed" />
        )}
      </dl>
      {session?.transport.kind === 'ReverseProxy' && (
        <p className="text-xs text-muted-foreground">
          The trusted proxy reports HTTPS. Check the proxy for the public handshake.
        </p>
      )}
      {!session && !query.isFetching && (
        <p className="text-xs text-muted-foreground">
          No transport evidence is available for this session on the responding Core.
        </p>
      )}
    </DetailSection>
  );
}
