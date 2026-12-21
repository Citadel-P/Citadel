import type { ReactNode } from 'react';
import type { IngressTransportView } from '@/api/generated/api.types';
import { StateBadge } from './state-badge';

export function SecurityFact({
  label,
  value,
  source = 'Configured',
  warning = false,
}: {
  label: string;
  value?: ReactNode;
  source?: 'Configured' | 'Observed' | 'Reported' | null;
  warning?: boolean;
}) {
  const evidence = value == null ? 'Unknown' : source;
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 py-2.5 first:pt-0 last:pb-0">
      <dt className="text-sm text-muted-foreground">{label}</dt>
      <dd className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2 text-sm">
        {value != null && <span className="min-w-0 font-medium wrap-anywhere">{value}</span>}
        {evidence && (
          <StateBadge
            value={evidence}
            tone={value == null ? 'unknown' : warning ? 'warning' : source === 'Configured' ? 'neutral' : 'info'}
          />
        )}
      </dd>
    </div>
  );
}

export function IngressFacts({ transport, label }: { transport?: IngressTransportView | null; label: string }) {
  if (!transport) return <SecurityFact label={label} />;
  if (transport.kind === 'ReverseProxy')
    return (
      <>
        <SecurityFact label="Client to proxy" />
        <SecurityFact label="Core listener" value="Cleartext" warning source="Observed" />
      </>
    );
  if (transport.kind === 'Cleartext') return <SecurityFact label={label} value="Cleartext" warning source="Observed" />;
  const group = transport.keyExchange;
  const exchangeLabel =
    group === 'X25519MLKEM768'
      ? 'Hybrid key exchange'
      : group && ['X25519', 'secp256r1', 'secp384r1'].includes(group)
        ? 'Classical key exchange'
        : 'Key exchange';
  return (
    <>
      <SecurityFact label={label} value={transport.version} source="Observed" />
      <SecurityFact label={exchangeLabel} value={group} source="Observed" />
      <SecurityFact label="Cipher suite" value={transport.cipher} source="Observed" />
    </>
  );
}
