import { useState } from 'react';
import { DescribedSelect } from '@/components/custom/described-select';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  changeEndpoint,
  changeProvider,
  connectionFeedback,
  hasConnection,
  providers,
  type Provider,
  type S3Spec,
} from '../presets';

const options = Object.entries(providers).map(([value, info]) => ({ value: value as Provider, ...info }));

export function useS3Preset(spec: S3Spec, creating: boolean) {
  const [selected, select] = useState<Provider>('custom');
  const [regionEdited, setRegionEdited] = useState(false);
  const provider = creating ? selected : 'custom';
  const preset = providers[provider];
  const reset = (next: Provider = 'custom') => {
    select(next);
    setRegionEdited(false);
  };
  return {
    preset,
    regionRequired: provider !== 'custom',
    reset,
    showLookup: provider === 'custom',
    showHttp: provider === 'custom' || provider === 'minio',
    ...connectionFeedback(provider, spec),
    changeEndpoint: (value: string) =>
      creating ? changeEndpoint(spec, provider, value, regionEdited) : { endpoint: value },
    changeRegion: (value: string) => {
      setRegionEdited(true);
      return { region: value || null };
    },
    selector: (onChange: (spec: S3Spec) => void, disabled?: boolean) => (
      <ProviderSelector
        value={provider}
        disabled={disabled}
        populated={hasConnection(spec, regionEdited ? null : preset.region)}
        onChange={(next) => {
          reset(next);
          onChange(changeProvider(spec, next));
        }}
      />
    ),
  };
}

function ProviderSelector({
  value,
  disabled,
  populated,
  onChange,
}: {
  value: Provider;
  disabled?: boolean;
  populated: boolean;
  onChange: (provider: Provider) => void;
}) {
  const [pending, setPending] = useState<Provider>();
  return (
    <>
      <DescribedSelect
        aria-label="Storage provider"
        className="w-full max-w-lg"
        value={value}
        disabled={disabled}
        options={options}
        onValueChange={(next) => {
          if (next === value) return;
          if (populated) setPending(next);
          else onChange(next);
        }}
      />
      <Dialog
        open={!!pending}
        onOpenChange={(open) => {
          if (!open) setPending(undefined);
        }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Switch to {pending && providers[pending].label}?</DialogTitle>
            <DialogDescription>
              This clears the endpoint, region, bucket lookup, insecure HTTP setting and S3 credential selections. Your
              name, bucket, prefix and Restic password will stay in place.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setPending(undefined)}>
              Cancel
            </Button>
            <Button
              type="button"
              disabled={disabled}
              onClick={() => {
                if (pending) onChange(pending);
                setPending(undefined);
              }}>
              Switch provider
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
