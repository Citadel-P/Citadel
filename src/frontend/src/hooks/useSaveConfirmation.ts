import { useEffect, useState } from 'react';

export function useSaveConfirmation<T extends string | true = true>() {
  const [saved, setSaved] = useState<T | false>(false);

  useEffect(() => {
    if (!saved) return;
    const timeout = window.setTimeout(() => setSaved(false), 3000);
    return () => window.clearTimeout(timeout);
  }, [saved]);

  return [saved, setSaved] as const;
}
