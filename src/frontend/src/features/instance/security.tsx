import {
  ArrowUpRight,
  ChevronDown,
  Database,
  ExternalLink,
  KeyRound,
  Network,
  ShieldCheck,
  type LucideIcon,
} from 'lucide-react';
import { useContext, type ReactNode } from 'react';
import { Link } from 'react-router';
import { useBuildPoolInventory } from '@/features/build-pools/useBuildPoolsGroup';
import { RealtimeContext } from '@/lib/context/realtime-context';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { PlatformConnectorType, PlatformStatus, type InstanceSecurityView } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import { hybridSignatureAlgorithms } from '@/components/custom/agent-authentication';
import { IngressFacts, SecurityFact } from '@/components/custom/transport-security';
import { StateBadge } from '@/components/custom/state-badge';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { securityChecks } from './security-checks';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { useRead } from '@/lib/hooks';

function SecurityGroup({ title, icon: Icon, children }: { title: string; icon: LucideIcon; children: ReactNode }) {
  return (
    <section className="min-w-0 space-y-3">
      <h4 className="flex items-center gap-2 text-sm font-semibold">
        <Icon aria-hidden="true" className="size-4 text-muted-foreground" />
        {title}
      </h4>
      <dl className="@container divide-y text-sm">{children}</dl>
    </section>
  );
}

export function InstanceSecurity() {
  const realtime = useContext(RealtimeContext);
  const query = useRead('getInstanceSecurity', undefined, { refetchOnMount: 'always', retry: false });
  const snapshot = query.data?.data;
  if (query.isError)
    return (
      <AlertMessage
        type="error"
        action={
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={query.isFetching}
            onClick={() => void query.refetch()}>
            Retry
          </Button>
        }>
        Could not load control plane security.
      </AlertMessage>
    );
  if (!snapshot) return <Loader label="Loading control plane security…" />;
  return realtime?.groups ? <LiveSecurity snapshot={snapshot} /> : <SecurityOverview snapshot={snapshot} />;
}

function LiveSecurity({ snapshot }: { snapshot: InstanceSecurityView }) {
  const { pools, isConnected, error } = useBuildPoolInventory();
  const edgePools = isConnected
    ? pools
        .filter((pool) => pool.enabled && !pool.archivedAt && pool.connectionStatus === 'Connected')
        .map((pool) => pool.name)
    : [];
  return <SecurityOverview snapshot={snapshot} edgePools={edgePools} poolError={!!error} />;
}

function SecurityOverview({
  snapshot,
  edgePools = [],
  poolError,
}: {
  snapshot: InstanceSecurityView;
  edgePools?: string[];
  poolError?: boolean;
}) {
  const inventory = useContext(PlatformInventoryContext);
  const live = inventory?.platformsLive && !inventory.isLoading ? inventory.platforms : undefined;
  const online = live ? live.filter((platform) => platform.status === PlatformStatus.Online) : [];
  const agents = {
    edgePools,
    direct: online.filter((platform) => platform.connectorType === PlatformConnectorType.Agent),
    edge: online.filter((platform) => platform.connectorType === PlatformConnectorType.EdgeAgent),
  };
  const checks = securityChecks(snapshot, agents);
  const review = checks.filter((check) => check.status === 'Review').length;
  const unknown = checks.filter((check) => check.status === 'Unknown').length;
  const summary = [
    review && (review === 1 ? '1 setting needs attention' : review + ' settings need attention'),
    unknown && (unknown === 1 ? '1 check unavailable' : unknown + ' checks unavailable'),
    !live && 'Platform inventory unavailable',
    poolError && 'Build Pool inventory unavailable',
  ]
    .filter(Boolean)
    .join(' · ');
  return (
    <div className="@container">
      <p className="mb-3 text-sm text-muted-foreground empty:hidden" aria-live="polite">
        {summary}
      </p>
      <div className="overflow-hidden rounded-md border divide-y">
        {checks.map(({ title, status, label, summary, guidance, guide, showRuntimeLink, platforms, pools }) => (
          <Collapsible key={title}>
            <div className="flex items-center gap-1 pr-2 hover:bg-muted/30">
              <CollapsibleTrigger className="group grid min-w-0 flex-1 grid-cols-[auto_1fr] items-start gap-2 py-3 pl-3 pr-1 text-left @min-[26rem]:flex @min-[26rem]:items-center focus-visible:outline-ring focus-visible:-outline-offset-2">
                <ChevronDown
                  aria-hidden="true"
                  className="size-4 shrink-0 -rotate-90 text-muted-foreground group-data-[state=open]:rotate-0 @max-[26rem]:mt-0.5"
                />
                <span className="flex min-w-0 flex-1 flex-col gap-1 text-sm @min-[52rem]:flex-row @min-[52rem]:items-center @min-[52rem]:gap-4">
                  <span className="font-medium @min-[52rem]:w-48 @min-[52rem]:shrink-0">{title}</span>
                  <span className="wrap-anywhere text-muted-foreground">{summary}</span>
                </span>
                <StateBadge kind="security" value={status} label={label} className="col-start-2" />
              </CollapsibleTrigger>
              <a
                className="inline-flex min-h-8 min-w-8 shrink-0 items-center justify-center gap-1 rounded-sm text-sm text-muted-foreground hover:bg-muted hover:text-primary @max-[26rem]:mt-1.5 @max-[26rem]:self-start"
                href={guide}
                target="_blank"
                rel="noopener noreferrer"
                aria-label={title + ' guide'}>
                <span className="hidden @sm:inline">Guide</span>
                <ExternalLink aria-hidden="true" className="size-3.5" />
              </a>
            </div>
            <CollapsibleContent className="max-w-3xl space-y-2 pb-4 pl-9 pr-4 text-sm leading-relaxed">
              <p>{guidance}</p>
              {showRuntimeLink && (
                <a className="table-link" href="#runtime">
                  Go to Runtime settings
                </a>
              )}
              {pools && pools.length > 0 && (
                <p className="max-h-40 overflow-y-auto wrap-anywhere text-muted-foreground">
                  Connected Build Pools · {pools.join(', ')}
                </p>
              )}
              {platforms && platforms.length > 0 && (
                <div className="max-h-40 overflow-y-auto">
                  <p className="text-xs text-muted-foreground">Review individual connections in Platform → Security</p>
                  <ul className="flex flex-wrap gap-x-4 gap-y-1">
                    {platforms.map(({ id, name }) => (
                      <li key={id} className="min-w-0">
                        <Link
                          className="table-link inline-flex max-w-full items-center gap-1 text-primary"
                          to={`/platforms/edit/${id}#security`}
                          target="_blank"
                          rel="noopener noreferrer"
                          aria-label={`View platform security for ${name}`}>
                          <span className="wrap-anywhere">{name}</span>
                          <ArrowUpRight aria-hidden="true" className="size-3.5 shrink-0" />
                        </Link>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </CollapsibleContent>
          </Collapsible>
        ))}
      </div>
      <Collapsible>
        <CollapsibleTrigger asChild>
          <Button type="button" variant="ghost" size="sm" className="group -ml-2 mt-2 text-muted-foreground">
            <ChevronDown aria-hidden="true" className="size-4 group-data-[state=open]:rotate-180" />
            Technical details
          </Button>
        </CollapsibleTrigger>
        <CollapsibleContent>
          <TechnicalDetails snapshot={snapshot} />
        </CollapsibleContent>
      </Collapsible>
    </div>
  );
}

function keyLabel(purpose: string, algorithm: string) {
  return (
    <>
      {purpose}
      <span className="hidden @min-[25rem]:inline"> · </span>
      <span className="block text-xs @min-[25rem]:inline @min-[25rem]:text-sm">{algorithm}</span>
    </>
  );
}

function TechnicalDetails({ snapshot }: { snapshot: InstanceSecurityView }) {
  const { configuration, databaseBackend: backend, ingress } = snapshot;
  return (
    <div className="mt-2 grid gap-x-8 gap-y-5 rounded-md border bg-sidebar p-4 @min-[48rem]:grid-cols-2">
      <SecurityGroup title="API connection" icon={Network}>
        <SecurityFact label="Public URL" value={configuration.apiHttps ? 'HTTPS' : 'HTTP'} />
        <IngressFacts transport={ingress} client="Browser" />
      </SecurityGroup>
      <SecurityGroup title="PostgreSQL" icon={Database}>
        <SecurityFact label="Core TLS mode" value={snapshot.databaseSslMode} />
        <SecurityFact
          label="Database session"
          value={backend ? (backend.encrypted ? (backend.version ?? 'TLS') : 'No TLS') : null}
          source="Reported"
          warning={backend?.encrypted === false}
        />
        {backend?.encrypted && (
          <>
            <SecurityFact label="Cipher suite" value={backend.cipher} source="Reported" />
            <SecurityFact
              label="Client certificate"
              value={backend.clientCertificate ? 'Presented' : 'Not presented'}
              source="Reported"
            />
          </>
        )}
      </SecurityGroup>
      <SecurityGroup title="Agent policy" icon={ShieldCheck}>
        <SecurityFact label="Authentication" value="Hybrid (PQC)" />
        <SecurityFact
          label="Direct Agent policy"
          value={snapshot.requireDirectAgentHttps ? 'HTTPS required' : 'HTTPS optional'}
        />
        <SecurityFact label="Edge public URL" value={configuration.edgeHttps ? 'HTTPS' : 'HTTP'} />
      </SecurityGroup>
      <SecurityGroup title="Key sources" icon={KeyRound}>
        <SecurityFact
          source={null}
          label={keyLabel('Secret encryption', 'AES-256-GCM')}
          value={configuration.externalEncryptionKey ? 'Environment' : 'Data directory'}
        />
        <SecurityFact
          source={null}
          label={keyLabel('JWT signing', 'HS256')}
          value={configuration.externalSigningKey ? 'Environment' : 'Data directory'}
        />
        <SecurityFact
          source={null}
          label={keyLabel('Direct Agent signing', hybridSignatureAlgorithms)}
          value={configuration.customAgentSigningKey ? 'Custom file' : 'Data directory'}
        />
      </SecurityGroup>
    </div>
  );
}
