import { useRef, useState } from 'react';
import { useParams } from 'react-router';
import { Network } from 'lucide-react';
import type { NetworkView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { hasCapability } from '@/lib/resource-capabilities';
import { NetworkDetailsSheet } from '../network-details-sheet';

export function NetworkMapAction({ network }: { network: NetworkView }) {
  const { platformId } = useParams<{ platformId: string }>();
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  if (!platformId || !hasCapability(network, 'canRead')) return null;

  return (
    <>
      <Button
        ref={trigger}
        type="button"
        variant="outline"
        size="sm"
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(true)}>
        <Network className="size-4" aria-hidden="true" />
        View connections
      </Button>
      {open && (
        <NetworkDetailsSheet
          network={network}
          networks={[network]}
          platformId={platformId}
          context="details"
          onClose={() => setOpen(false)}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            trigger.current?.focus();
          }}
        />
      )}
    </>
  );
}
