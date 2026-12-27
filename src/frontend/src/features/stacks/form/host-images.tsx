import { useState } from 'react';
import {
  BuildRunStatus,
  LookupResourceType,
  type HostImagesView,
  type HostPrebuiltView,
} from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import { FieldSelect } from '@/components/custom/form-builder';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { useRead } from '@/lib/hooks';

function PublishedImage({
  value,
  registryId,
  onChange,
}: {
  value: HostPrebuiltView;
  registryId: string;
  onChange: (b: HostPrebuiltView) => void;
}) {
  const projects = useRead('listBuildProjects');
  const runs = useRead(
    'listBuildRuns',
    { query: { projectId: value.projectId, limit: 50 } },
    { enabled: !!value.projectId },
  );
  const published = (runs.data?.data.runs ?? []).filter(
    (run) =>
      run.status === BuildRunStatus.Succeeded &&
      run.registryId === registryId &&
      run.imageReferences.length > 0 &&
      run.imageDigest?.startsWith('sha256:'),
  );
  return (
    <div className="grid min-w-0 flex-1 gap-2 sm:grid-cols-3">
      <Input
        aria-label="Compose service"
        placeholder="Compose service"
        value={value.service}
        onChange={(e) => onChange({ ...value, service: e.target.value })}
      />
      <FieldSelect
        value={value.projectId}
        placeholder="Build project"
        options={(projects.data?.data.projects ?? []).map((p) => ({ value: p.id, label: p.name }))}
        onChange={(projectId) => onChange({ ...value, projectId, runId: '', reference: '' })}
      />
      <FieldSelect
        value={value.runId}
        placeholder="Published build"
        disabled={!value.projectId}
        options={published.map((run) => ({ value: run.id, label: run.imageReferences[0] }))}
        onChange={(runId) => {
          const run = published.find((r) => r.id === runId);
          if (!run?.imageDigest) return;
          const repository = run.imageReferences[0].split('@')[0].replace(/:[^/]+$/, '');
          onChange({ ...value, runId, reference: repository + '@' + run.imageDigest });
        }}
      />
      {value.reference && <p className="break-all font-mono text-xs sm:col-span-3">{value.reference}</p>}
    </div>
  );
}

export function HostImages({
  stackId,
  value,
  onChange,
}: {
  stackId?: string;
  value?: HostImagesView | null;
  onChange: (images?: HostImagesView) => void;
}) {
  const [open, setOpen] = useState(!!value);
  return (
    <details
      className="space-y-2 text-sm md:col-span-2"
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary className="cursor-pointer">Registry and published images</summary>
      {open && (
        <>
          <p className="text-muted-foreground">
            Preload the exact images on this daemon before review. A published build overrides only the selected service
            image. The original CLI keeps the image in the YAML.
          </p>
          <ResourceSelectorField
            sourceType={LookupResourceType.Stack}
            targetType={LookupResourceType.Registry}
            sourceResourceId={stackId}
            selected={value?.registryId}
            placeholder="Select Container Registry"
            onSelect={(v: { id: string } | null | undefined) =>
              onChange(v?.id ? { registryId: v.id, prebuilt: [] } : undefined)
            }
          />
          {value && (
            <>
              {value.prebuilt.map((entry, index) => (
                <div className="flex items-start gap-2" key={index}>
                  <PublishedImage
                    value={entry}
                    registryId={value.registryId}
                    onChange={(next) =>
                      onChange({ ...value, prebuilt: value.prebuilt.map((b, i) => (i === index ? next : b)) })
                    }
                  />
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => onChange({ ...value, prebuilt: value.prebuilt.filter((_, i) => i !== index) })}>
                    Remove
                  </Button>
                </div>
              ))}
              <Button
                type="button"
                variant="outline"
                onClick={() =>
                  onChange({
                    ...value,
                    prebuilt: [...value.prebuilt, { service: '', projectId: '', runId: '', reference: '' }],
                  })
                }>
                Use a published image
              </Button>
            </>
          )}
        </>
      )}
    </details>
  );
}
