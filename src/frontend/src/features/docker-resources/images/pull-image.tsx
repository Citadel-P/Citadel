import { Button } from '@/components/ui/button';
import { Download, Minus, Plus } from 'lucide-react';
import { useInlineSubHeader, useTaskSheet } from '@/lib/atoms';
import { useState } from 'react';
import { cn } from '@/lib/utils';
import { Input } from '@/components/ui/input';
import { LookupResourceType, AuthorizedRegistryView } from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import { AlertMessage } from '@/components/custom/alert-message';
import { useAppContext } from '@/lib/context/app-context';
import { hasCapabilities } from '@/lib/resource-capabilities';

export const PullButton = () => {
  const { open, toggle } = useInlineSubHeader('Image');
  const canPull = useCanPullImage();

  return (
    <Button
      type="button"
      aria-expanded={open}
      onClick={toggle}
      disabled={!canPull}
      className="inline-flex items-center bg-primary hover:bg-primary/80 font-medium rounded-sm text-sm px-2.5 py-2.5">
      {open ? <Minus className="h-3 w-3 ml-1" /> : <Plus className="h-3 w-3 ml-1" />} Pull Image
    </Button>
  );
};

export default function PullImageForm({
  embedded = false,
  initialReference = '',
  initialRegistry,
  sourceImageId,
  onSubmitted,
}: {
  embedded?: boolean;
  initialReference?: string;
  initialRegistry?: Pick<AuthorizedRegistryView, 'id' | 'name'>;
  sourceImageId?: string;
  onSubmitted?: () => void;
} = {}) {
  const { open: openSheet } = useTaskSheet('Image');
  const { open } = useInlineSubHeader('Image');
  const [image, setImage] = useState(initialReference);
  const [registry, setRegistry] = useState<Pick<AuthorizedRegistryView, 'id' | 'name'> | undefined>(initialRegistry);
  const { currentPlatform } = useAppContext();
  const [initialPlatformId] = useState(currentPlatform?.id);
  const platformId = currentPlatform?.id;
  const canPull = useCanPullImage() && (!sourceImageId || initialPlatformId === platformId);

  const handleRegistrySelect = (newRegistry: Pick<AuthorizedRegistryView, 'id' | 'name'> | undefined) => {
    setRegistry(newRegistry);
  };

  const submit = (e?: React.SubmitEvent) => {
    e?.preventDefault();
    if (!image || !registry || !canPull) return;

    openSheet({
      kind: 'pull',
      payload: {
        imageTag: image,
        registryId: registry.id,
        platformId,
        sourceImageId,
      },
    });
    onSubmitted?.();
  };

  return (
    <div className={embedded || open ? 'mb-1' : '-mt-(--section-gap)'}>
      <div
        className={cn(
          'grid transition-all duration-300 ease-in-out',
          embedded || open ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0 invisible',
        )}>
        <div className="overflow-hidden">
          <div className="rounded-sm border p-1 px-2 bg-background">
            <form onSubmit={submit} className="sm:flex flex flex-col gap-5 p-2">
              <div className="flex flex-col items-baseline">
                <div className="font-semibold text-sm">Pull Image</div>
                <div className="text-sm text-muted-foreground">
                  Downloads the image to this host. Does not redeploy workloads.
                </div>
              </div>

              <div className="flex flex-col sm:flex-row sm:items-baseline">
                <div className="flex-none w-full sm:w-36 text-sm font-medium">Registry</div>
                <ResourceSelectorField
                  sourceType={LookupResourceType.Image}
                  targetType={LookupResourceType.Registry}
                  selected={registry}
                  onSelect={handleRegistrySelect}
                  placeholder="Select Registry"
                  className="text-sm"
                />
              </div>

              <div className="flex flex-col sm:flex-row sm:items-baseline">
                <div className="flex-none w-full sm:w-36 text-sm font-medium">Image</div>
                <Input
                  placeholder="e.g. nginx:latest or my-app:1.0"
                  value={image}
                  readOnly={!!sourceImageId}
                  onChange={(e) => setImage(e.target.value)}
                  className="text-sm w-full max-w-lg"
                />
              </div>

              <div className="flex flex-col sm:flex-row sm:items-baseline">
                <div className="flex-none w-full sm:w-36 text-sm" />
                <Button
                  type="submit"
                  className="gap-2 text-sm"
                  variant="outline"
                  disabled={!image || !registry || !canPull}>
                  Pull image
                  <Download className="w-4 h-4" />
                </Button>
              </div>

              <AlertMessage type="info" title="">
                <div className="flex flex-row gap-1">
                  <div className="font-semibold text-sm">Tip:</div>
                  <div className="font-normal">
                    Looking to run containers? Create a Deployment for a single container or a Stack for multiple
                    containers.
                  </div>
                </div>
              </AlertMessage>
            </form>
          </div>
        </div>
      </div>
    </div>
  );
}

function useCanPullImage() {
  const { currentPlatform } = useAppContext();
  return currentPlatform?.capabilities?.canPull === true && hasCapabilities(currentPlatform, ['canRead']);
}
