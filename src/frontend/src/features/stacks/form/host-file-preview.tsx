import { FileText, FolderOpen, LockKeyhole } from 'lucide-react';
import type { HostFilePreviewView, HostProjectFileView } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';

const labels: Record<string, string> = {
  compose: 'Compose',
  project: 'Project environment',
  env_file: 'Service environment',
  label_file: 'Service labels',
  configs: 'Configuration',
  secrets: 'Secret',
  bind: 'Data mount',
};

function FileRow({ file }: { file: HostProjectFileView }) {
  const hidden = file.role === 'secrets';
  const Icon = hidden ? LockKeyhole : file.role === 'bind' ? FolderOpen : FileText;
  return (
    <li className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2 text-sm">
      <div className="flex min-w-0 flex-[1_1_9rem] items-center gap-2">
        <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        <div className="min-w-0">
          <code className="break-all">{file.path}</code>
          <p className="text-xs text-muted-foreground">
            {labels[file.role] ?? 'File'}
            {file.present && file.optional && ' · Optional'}
            {['bind', 'configs', 'secrets'].includes(file.role) && (file.readOnly ? ' · Read-only' : ' · Read/write')}
          </p>
        </div>
      </div>
      {!file.present ? (
        file.optional ? (
          <StateBadge value="Optional · absent" tone="unknown" />
        ) : (
          <StateBadge
            value={['bind', 'configs', 'secrets'].includes(file.role) ? 'Unavailable' : 'Missing'}
            tone="danger"
          />
        )
      ) : hidden ? (
        <StateBadge value="Protected" tone="special" />
      ) : (
        <StateBadge value="Found" tone="success" />
      )}
    </li>
  );
}

export function HostFilePreview({ preview }: { preview: HostFilePreviewView }) {
  const files = preview.files.filter((file) => file.role !== 'bind');
  const mounts = preview.files.filter((file) => file.role === 'bind');
  const missing = preview.files.some((file) => !file.present && !file.optional);
  return (
    <section
      aria-label="Compose project preview"
      className="min-w-0 space-y-3 rounded-md border bg-sidebar p-3 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <strong className="break-all">{preview.needsName ? 'Compose project' : preview.selection.projectName}</strong>
        {preview.services.length > 0 && (
          <span className="text-muted-foreground">
            {preview.services.length} {preview.services.length === 1 ? 'service' : 'services'}
          </span>
        )}
      </div>
      {preview.services.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {preview.services.map((service) => (
            <code key={service} className="break-all rounded border bg-background px-2 py-0.5 text-xs">
              {service}
            </code>
          ))}
        </div>
      )}
      <ul className="divide-y rounded-md border bg-background" aria-label="Project files">
        {files.map((file) => (
          <FileRow key={JSON.stringify([file.path, file.role])} file={file} />
        ))}
      </ul>
      {mounts.length > 0 && (
        <ul aria-label="Data mounts" className="divide-y rounded-md border bg-background">
          {mounts.map((file) => (
            <FileRow key={JSON.stringify([file.path, file.readOnly])} file={file} />
          ))}
        </ul>
      )}
      {missing && (
        <p role="alert" className="text-status-danger-foreground">
          Check the required files, mount paths and access on the host, then load again.
        </p>
      )}
      {preview.needsName && (
        <p role="alert">Set the Compose project name in Advanced → Compose Settings, then load again.</p>
      )}
      {!missing && !preview.canRender && (
        <p>Files only. A supported Docker Compose plugin is required to import or deploy.</p>
      )}
      <p className="text-xs text-muted-foreground">
        Environment values and secret contents stay hidden. Data mounts are checked without reading application data.
      </p>
    </section>
  );
}
