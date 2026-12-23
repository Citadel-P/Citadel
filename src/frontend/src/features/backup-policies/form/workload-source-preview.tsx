import { previewWorkload } from '../hooks/useBackupSourcePreview';
import type { BackupSourcePreview } from '@/api/generated/api.types';
import { Badge } from '@/components/ui/badge';
import { CitadelIcons } from '@/lib/icons';
import { FolderOpen, LoaderCircle, TriangleAlert } from 'lucide-react';
import { isWorkloadBackupVolume } from '../coverage';

export function WorkloadSourcePreview({
  kind,
  preview,
  isLoading,
  hasSelection,
}: {
  kind: 'Stack' | 'Deployment' | 'SwarmService';
  preview?: BackupSourcePreview;
  isLoading: boolean;
  hasSelection: boolean;
}) {
  const label = kind === 'SwarmService' ? 'Swarm Service' : kind.toLowerCase();
  const Icon = CitadelIcons[kind];
  if (!hasSelection) {
    return (
      <div className="text-xs text-muted-foreground">
        Select a {label} to preview {kind === 'SwarmService' ? 'its task storage' : 'resolved storage'}.
      </div>
    );
  }

  if (isLoading) {
    return (
      <div className="inline-flex items-center gap-2 text-xs text-muted-foreground">
        <LoaderCircle className="size-3.5 animate-spin" />
        Loading {label} storage...
      </div>
    );
  }

  if (!preview) return <p className="text-xs text-muted-foreground">Storage preview unavailable.</p>;
  const includedVolumes = preview.volumes.filter((volume) => isWorkloadBackupVolume(kind, volume));
  const excludedCount = preview.volumes.length - includedVolumes.length;
  const { name } = previewWorkload(preview);

  return (
    <div className="rounded-sm border border-border/70 bg-muted/20 p-3">
      <div className="flex min-w-0 flex-col gap-3">
        <div className="flex min-w-0 flex-wrap items-center gap-2 text-sm">
          <Icon className="size-3.5 text-muted-foreground" />
          <span className="font-medium">{name}</span>
          <span className="text-muted-foreground">on</span>
          <span className="truncate text-muted-foreground">{preview.platformName}</span>
        </div>

        {includedVolumes.length > 0 ? (
          <div className="flex flex-wrap gap-1.5">
            {includedVolumes.map((volume) => {
              const node = volume.nodeHostname ?? (kind === 'SwarmService' ? volume.dockerNodeId : null);
              return (
                <div
                  key={`${volume.dockerNodeId ?? ''}:${volume.name}`}
                  className="inline-flex min-w-0 max-w-full items-center gap-1.5 rounded-sm border bg-background px-2 py-1 text-xs">
                  {volume.kind === 'BindMount' ? (
                    <FolderOpen className="size-3 shrink-0 text-muted-foreground" />
                  ) : (
                    <CitadelIcons.Volume className="size-3 shrink-0 text-muted-foreground" />
                  )}
                  <span className="truncate" title={volume.name}>
                    {volume.name}
                  </span>
                  {node && (
                    <span className="truncate text-muted-foreground" title={node}>
                      {node}
                    </span>
                  )}
                  {kind !== 'SwarmService' && (
                    <Badge variant="secondary" className="h-5 rounded-sm px-1.5 text-3xs">
                      {volumeKindLabel(volume.kind)}
                    </Badge>
                  )}
                  {kind !== 'Deployment' && volume.isShared && (
                    <Badge variant="outline" className="h-5 rounded-sm px-1.5 text-3xs">
                      Shared
                    </Badge>
                  )}
                  {volume.hasBackupCoverage && (
                    <Badge variant="outline" className="h-5 rounded-sm px-1.5 text-3xs">
                      {volume.kind === 'BindMount' ? 'Host-path policy configured' : 'Volume policy configured'}
                    </Badge>
                  )}
                </div>
              );
            })}
          </div>
        ) : (
          <div className="text-xs text-muted-foreground">
            {kind === 'SwarmService'
              ? 'No supported local named Volumes were resolved.'
              : `No supported volumes or bind mounts were resolved for this ${label}.`}
          </div>
        )}

        {kind === 'Deployment' && (
          <>
            {' '}
            <p className="text-xs text-muted-foreground">
              Includes named volumes declared in the saved deployment configuration and supported bind mounts discovered
              from its synchronized container on standalone Docker. Tmpfs mounts and the container writable layer are
              excluded.
            </p>
            {excludedCount > 0 && (
              <p className="text-xs text-status-warning-foreground">
                {excludedCount} {excludedCount === 1 ? 'Docker volume is' : 'Docker volumes are'} not included in this
                deployment backup. Configure a separate Docker volume policy to back them up.
              </p>
            )}
          </>
        )}
        {preview.warnings.length > 0 && (
          <div className="flex flex-col gap-1.5 border-t border-dashed pt-3">
            {preview.warnings.map((warning) => (
              <div key={warning} className="flex items-start gap-2 text-xs text-status-warning-foreground">
                <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
                <span>{warning}</span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function volumeKindLabel(kind: string) {
  switch (kind) {
    case 'DockerVolume':
      return 'Volume';
    case 'BindMount':
      return 'Bind mount';
    case 'DeclaredNamed':
      return 'Declared';
    case 'ExternalNamed':
      return 'External';
    case 'AnonymousNamed':
      return 'Runtime';
    default:
      return kind;
  }
}
