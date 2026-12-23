import { useContext } from 'react';
import { RealtimeContext } from '@/lib/context/realtime-context';

export const hybridSignatureAlgorithms = 'Ed25519 + ML-DSA-44';

export function useAgentStatusInterrupted(group?: string) {
  const live = useContext(RealtimeContext);
  if (!live?.groups) return false;
  return live.liveConnectionState !== 'connected' || (group !== undefined && !live.groups.isGroupLive(group));
}

export function agentEndpointScheme(address: string) {
  return /^https:\/\//i.test(address) ? 'HTTPS' : /^http:\/\//i.test(address) ? 'HTTP' : null;
}

// Only describe the signature suite for protocols whose authentication we know.
export function edgeSignatureAlgorithms(protocolVersion?: number | null) {
  return protocolVersion === 3 ? hybridSignatureAlgorithms : undefined;
}
