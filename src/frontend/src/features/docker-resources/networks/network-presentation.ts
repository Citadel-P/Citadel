import type { NetworkUsageEntry, NetworkView, RuntimeIpamConfig } from '@/api/generated/api.types';

export function networkAddresses(network: NetworkView, field: 'subnet' | 'gateway' | 'ipRange'): string[] {
  return [
    ...new Set(
      (network.ipam?.config ?? []).flatMap((config: RuntimeIpamConfig) => (config[field] ? [config[field]!] : [])),
    ),
  ];
}

export function networkProperties(network: NetworkView): string[] {
  return [
    network.internal && 'Internal',
    network.attachable && 'Attachable',
    network.ingress && 'Ingress',
    network.configOnly && 'Configuration only',
  ].filter((value): value is string => !!value);
}

export function isStackOwner(network: NetworkView, entry: NetworkUsageEntry): boolean {
  return (
    entry.workloadKind === 'Stack' &&
    !!entry.workloadId &&
    entry.workloadId.toLowerCase() === network.labels?.['com.citadel.stack-id']?.toLowerCase()
  );
}

export function isProjectMatch(network: NetworkView, entry: NetworkUsageEntry): boolean {
  return (
    entry.relationship === 'SavedReference' &&
    entry.workloadKind === 'Stack' &&
    entry.reference === null &&
    !isStackOwner(network, entry)
  );
}

function requiresComposeCheck(network: NetworkView): boolean {
  return (
    network.labels?.['com.citadel.stack-id'] != null ||
    (network.scope === 'local' && network.labels?.['com.docker.compose.project'] != null)
  );
}

function isLocalComposeNetwork(network: NetworkView): boolean {
  return (
    network.scope === 'local' &&
    !!network.labels?.['com.docker.compose.project'] &&
    !!network.labels?.['com.docker.compose.network']
  );
}

// A Compose project label links the Stack in the explorer even when its
// saved configuration never names this network.
function matchesComposeProjectOnly(network: NetworkView): boolean {
  const usage = network.usage;
  return (
    isLocalComposeNetwork(network) &&
    !!usage?.entries.length &&
    !usage.truncated &&
    usage.entries.every((entry) => isProjectMatch(network, entry))
  );
}

// The list can report usage without returning every endpoint. An empty map
// therefore cannot establish that a network is unused or safe to remove.
export function networkUsage(network: NetworkView): { label: string; count?: number } {
  if (network.isStale) return { label: 'Unknown' };
  const count = Object.keys(network.containers ?? {}).length;
  if (count) return { label: `${count} connected ${count === 1 ? 'container' : 'containers'}`, count };
  const services = new Set(
    network.usage?.entries
      .filter((entry) => entry.relationship === 'ServiceNetwork')
      .map((entry) => entry.dockerServiceId),
  );
  if (services.size)
    return { label: `${services.size} observed ${services.size === 1 ? 'service' : 'services'}`, count: services.size };
  if (network.inUse) return { label: 'In use' };
  if (network.usage?.entries.some((entry) => isStackOwner(network, entry))) return { label: 'Stack-owned network' };
  const references = new Set(
    network.usage?.entries
      .filter((entry) => entry.relationship === 'SavedReference' && !isProjectMatch(network, entry))
      .map((entry) => `${entry.workloadKind}:${entry.workloadId}`),
  );
  if (references.size)
    return {
      label: `${references.size} saved ${references.size === 1 ? 'reference' : 'references'}`,
      count: references.size,
    };
  if (network.labels?.['com.citadel.stack-id'] != null || network.labels?.['com.docker.stack.namespace'] != null) {
    return { label: canDeleteNetwork(network) ? 'Orphaned Compose network' : 'Protected stack network' };
  }
  if (requiresComposeCheck(network) && !canDeleteNetwork(network)) return { label: 'Protected Compose network' };
  if (matchesComposeProjectOnly(network)) return { label: 'Compose project only' };
  return { label: 'No connected containers reported', count: 0 };
}

export function networkUsageLabel(network: NetworkView): string {
  return networkUsage(network).label;
}

export function filterNetworks(networks: NetworkView[], search: string): NetworkView[] {
  const term = search.trim().toLowerCase();
  if (!term) return networks;
  return networks.filter((network) =>
    [
      network.name,
      network.id,
      network.driver,
      network.scope,
      network.nodeHostname,
      ...networkAddresses(network, 'subnet'),
      ...(network.usage?.entries.flatMap((entry) => [entry.workloadName, entry.containerName, entry.serviceName]) ??
        []),
    ].some((value) => value?.toLowerCase().includes(term)),
  );
}

export function networkRowId(network: NetworkView): string {
  return JSON.stringify([network.dockerNodeId ?? null, network.id]);
}

// Shared by the list's map action and the map picker. Preserve filters while
// replacing the entire focus identity, including removal of an old node scope.
export function networkMapParams(current: URLSearchParams, platformId: string, network: NetworkView): URLSearchParams {
  const next = new URLSearchParams(current);
  next.delete('view');
  next.delete('networkContainer');
  next.set('network', network.id);
  next.set('networkPlatform', platformId);
  if (network.dockerNodeId) next.set('dockerNodeId', network.dockerNodeId);
  else next.delete('dockerNodeId');
  return next;
}

export function networkDetailsPath(platformId: string, network: NetworkView): string {
  const nodeQuery = network.dockerNodeId ? `?dockerNodeId=${encodeURIComponent(network.dockerNodeId)}` : '';
  return `/platforms/${platformId}/networks/${encodeURIComponent(network.id)}/${nodeQuery}`;
}

// Usage visibility is actor-scoped. Never use a filtered attachment count alone
// to decide whether deletion is allowed; the server repeats the live checks.
export function canDeleteNetwork(network: NetworkView): boolean {
  const entries = network.usage?.entries ?? [];
  return (
    !network.isSystem &&
    !network.isStale &&
    !network.dockerNodeId &&
    network.inUse === false &&
    !network.usage?.truncated &&
    (!entries.length ||
      (matchesComposeProjectOnly(network) && entries.every((entry) => !entry.workloadProcessing && !entry.isStale))) &&
    Object.keys(network.containers ?? {}).length === 0 &&
    network.labels?.['com.citadel.system'] == null &&
    network.labels?.['com.citadel.system-role'] == null &&
    network.labels?.['com.docker.stack.namespace'] == null &&
    (!requiresComposeCheck(network) ||
      (network.canRemoveOrphan === true && !!network.usage && isLocalComposeNetwork(network)))
  );
}
