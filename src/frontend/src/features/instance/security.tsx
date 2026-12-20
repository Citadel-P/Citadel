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
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { PlatformConnectorType, PlatformStatus, type InstanceSecurityView } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import { IngressFacts, SecurityFact } from '@/components/custom/transport-security';
import { StateBadge } from '@/components/custom/state-badge';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { securityChecks, type OnlineAgents } from './security-checks';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { useRead } from '@/lib/hooks';

function SecurityGroup({ title, icon: Icon, children }: { title: string; icon: LucideIcon; children: ReactNode }) {
  return (
    <section className="min-w-0 space-y-3 bg-sidebar py-4 last:pb-0 @min-[48rem]:last:odd:col-span-2 @min-[48rem]:odd:not-last:pr-6 @min-[48rem]:even:pl-6">
      <h4 className="flex items-center gap-2 text-sm font-semibold">
        <Icon aria-hidden="true" className="size-4 text-muted-foreground" />
        {title}
      </h4>
      <dl className="space-y-2 [&>div]:py-0">{children}</dl>
    </section>
  );
}

export function InstanceSecurity() {
  const inventory = useContext(PlatformInventoryContext);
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
  const online =
    inventory?.platformsLive && !inventory.isLoading
      ? (inventory.platforms?.filter((platform) => platform.status === PlatformStatus.Online) ?? [])
      : [];
  const agents = {
    direct: online.filter((platform) => platform.connectorType === PlatformConnectorType.Agent),
    edge: online.filter((platform) => platform.connectorType === PlatformConnectorType.EdgeAgent),
  };
  const checks = securityChecks(snapshot, agents);
  const review = checks.filter((check) => check.status === 'Review').length;
  const unknown = checks.filter((check) => check.status === 'Unknown').length;
  return (
    <div className="@container">
      <p className="pb-3 text-sm text-muted-foreground" aria-live="polite">
        Running on this Core · {review} to review · {unknown} unknown
      </p>
      <div className="divide-y border-y">
        {checks.map(({ title, status, summary, guidance, guide, showRuntimeLink, platforms }) => (
          <Collapsible key={title}>
            <div className="flex items-center gap-3">
              <CollapsibleTrigger className="group flex min-w-0 flex-1 items-center gap-3 rounded-sm py-3 text-left hover:bg-muted/30 focus-visible:outline-ring">
                <ChevronDown
                  aria-hidden="true"
                  className="size-4 shrink-0 -rotate-90 text-muted-foreground group-data-[state=open]:rotate-0"
                />
                <span className="flex min-w-0 flex-1 flex-col gap-1 text-sm @min-[48rem]:flex-row @min-[48rem]:items-center @min-[48rem]:gap-4">
                  <span className="font-medium @min-[48rem]:w-48 @min-[48rem]:shrink-0">{title}</span>
                  <span className="wrap-anywhere text-muted-foreground">{summary}</span>
                </span>
                <StateBadge kind="security" value={status} />
              </CollapsibleTrigger>
              <a
                className="table-link inline-flex min-h-8 min-w-8 shrink-0 items-center justify-center gap-1 text-sm"
                href={guide}
                target="_blank"
                rel="noopener noreferrer"
                aria-label={title + ' guide'}>
                <span className="hidden @sm:inline">Guide</span>
                <ExternalLink aria-hidden="true" className="size-3.5" />
              </a>
            </div>
            <CollapsibleContent className="max-w-3xl space-y-2 pb-4 pl-7 text-sm leading-relaxed">
              <p>{guidance}</p>
              {showRuntimeLink && (
                <a className="table-link" href="#runtime">
                  Go to Runtime settings
                </a>
              )}
              {platforms && (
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
          <Button type="button" variant="ghost" size="sm" className="group -ml-2 mt-3 text-muted-foreground">
            <ChevronDown aria-hidden="true" className="size-4 group-data-[state=open]:rotate-180" />
            Technical details
          </Button>
        </CollapsibleTrigger>
        <CollapsibleContent>
          <TechnicalDetails snapshot={snapshot} agents={agents} />
        </CollapsibleContent>
      </Collapsible>
    </div>
  );
}

function TechnicalDetails({ snapshot, agents }: { snapshot: InstanceSecurityView; agents: OnlineAgents }) {
  const { configuration, databaseBackend: backend, ingress } = snapshot;
  return (
    <div className="grid gap-px border-t bg-border @min-[48rem]:grid-cols-2">
      <SecurityGroup title="API connection" icon={Network}>
        <SecurityFact
          label="Public URL"
          value={configuration.apiHttps ? 'HTTPS' : 'HTTP'}
          warning={!configuration.apiHttps}
        />
        <IngressFacts transport={ingress} label="Connection to Core" />
      </SecurityGroup>
      <SecurityGroup title="PostgreSQL" icon={Database}>
        <SecurityFact
          label="Core TLS mode"
          value={snapshot.databaseSslMode}
          warning={snapshot.databaseSslMode !== 'verify-full'}
        />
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
      {(agents.direct.length > 0 || agents.edge.length > 0) && (
        <SecurityGroup title="Agent connections" icon={ShieldCheck}>
          {agents.direct.length > 0 && (
            <SecurityFact
              label="Direct Agent"
              value={snapshot.requireDirectAgentHttps ? 'HTTPS required' : 'HTTP permitted'}
              warning={!snapshot.requireDirectAgentHttps}
            />
          )}
          {agents.edge.length > 0 && (
            <SecurityFact
              label="Edge public URL"
              value={configuration.edgeHttps ? 'HTTPS' : 'HTTP'}
              warning={!configuration.edgeHttps}
            />
          )}
        </SecurityGroup>
      )}
      <SecurityGroup title="Key sources" icon={KeyRound}>
        <SecurityFact
          label="Secret encryption"
          value={configuration.externalEncryptionKey ? 'Environment' : 'Data directory'}
        />
        <SecurityFact label="JWT signing" value={configuration.externalSigningKey ? 'Environment' : 'Data directory'} />
      </SecurityGroup>
    </div>
  );
}
