import type { ReactNode } from 'react';
import type { IngressTransportView } from '@/api/generated/api.types';
import { StateBadge } from './state-badge';

const evidenceTone = {
  Configured: 'neutral',
  Observed: 'info',
  Reported: 'info',
  Verified: 'success',
  Unknown: 'unknown',
} as const;

export function SecurityFact({
  label,
  value,
  source = 'Configured',
  warning = false,
}: {
  label: ReactNode;
  value?: ReactNode;
  source?: keyof typeof evidenceTone | null;
  warning?: boolean;
}) {
  const evidence = value == null ? 'Unknown' : source;
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 py-1.5 text-sm first:pt-0 last:pb-0">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2 text-end font-normal">
        {value != null && <span className="min-w-0 wrap-anywhere">{value}</span>}
        {evidence && (
          <StateBadge
            value={evidence}
            className="min-h-5 font-normal"
            tone={warning && value != null ? 'warning' : evidenceTone[evidence]}
          />
        )}
      </dd>
    </div>
  );
}

export function IngressFacts({
  transport,
  client,
}: {
  transport?: IngressTransportView | null;
  client: 'Browser' | 'Agent';
}) {
  const label = 'Connection to Core';
  if (!transport) return <SecurityFact label={label} />;
  if (transport.kind === 'ReverseProxy')
    return (
      <>
        <SecurityFact label={client + ' → proxy'} value={transport.httpsReported ? 'HTTPS' : null} source="Reported" />
        {transport.httpsReported && <SecurityFact label="TLS key exchange" />}
        <SecurityFact
          label={transport.httpsReported ? 'Proxy → Core' : 'Core listener'}
          value="Cleartext"
          warning
          source="Observed"
        />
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
