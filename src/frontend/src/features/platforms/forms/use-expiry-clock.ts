import { useEffect, useState } from 'react';

// Repaint when a displayed observation or allowance expires. No server request is needed.
export function useExpiryClock(deadlines: number[]) {
  const [now, setNow] = useState(Date.now);
  const next = deadlines.reduce((first, at) => (at > now ? Math.min(first, at) : first), Infinity);
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const timeout = window.setTimeout(() => setNow(Date.now()), Math.min(2147483647, Math.max(1, next - Date.now())));
    return () => window.clearTimeout(timeout);
  }, [next, now]);
  return now;
}
