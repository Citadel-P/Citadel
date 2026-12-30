import { useRef, useState } from 'react';
import { Plus, Upload } from 'lucide-react';
import type { HostFileView, StackFileView } from '@/api/generated/api.types';
import { fileLocationError, WorkloadFileDialog, WorkloadFileMenu } from '@/components/custom/workload-file-dialog';
import { Button } from '@/components/ui/button';
import { fileReferences, isSopsDotenv, readWorkloadUploads } from '@/lib/compose-files';

type Kind = 'Environment' | 'Config';
type Destination = { path: string; kind: Kind };

export function isEnvironment(file: HostFileView) {
  return ['project', 'env_file', 'extra_env'].includes(file.role);
}

function missingKind(file: HostFileView): Kind | undefined {
  if (file.present || file.encrypted) return;
  if (isEnvironment(file)) return 'Environment';
  if (file.role === 'configs' || file.role === 'extra_config') return 'Config';
}

// A missing, selected input can be filled from either the menu or its own
// tab. Targeted uploads always use the selected path, even for nested files.
export function useHostFileAdd(
  files: HostFileView[],
  active: HostFileView | undefined,
  disabledReason: string | undefined,
  drafts: ReadonlyMap<string, { content: string }>,
  onAdd: (items: StackFileView[]) => void,
) {
  const [dialog, setDialog] = useState<Kind>();
  const [error, setError] = useState('');
  const input = useRef<HTMLInputElement>(null);
  const target = useRef<Destination | null>(null);
  const missing = active && missingKind(active);
  const reserved = (kind: string) => files.filter((file) => missingKind(file) !== kind);
  function add(items: StackFileView[]) {
    if (disabledReason || !items.length) return;
    if (drafts.size + items.length > 64) return setError('Save up to 64 files at a time.');
    for (const [i, item] of items.entries()) {
      if (item.kind === 'Config' && item.path.split('/').at(-1) === '.env')
        return setError('Add .env as an environment file.');
      const problem = fileLocationError(item, [...reserved(item.kind), ...items.slice(0, i)], 'compose.yaml');
      if (problem) return setError(item.path + ' — ' + problem);
    }
    setError('');
    onAdd(items);
  }
  function create({ path, kind }: Destination) {
    add([{ path, kind, project: false, content: '' }]);
    setDialog(undefined);
  }
  function upload(destination: Destination | null) {
    if (!input.current || disabledReason) return;
    target.current = destination;
    input.current.multiple = !destination;
    input.current.click();
  }

  return {
    menu: (
      <>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-sm text-muted-foreground">
            Manage Compose, environment and configuration files on the host.
          </span>
          <WorkloadFileMenu host disabledReason={disabledReason} onCreate={setDialog} onUpload={() => upload(null)} />
        </div>
        {!disabledReason && (
          <input
            type="file"
            hidden
            ref={input}
            multiple
            onChange={async (event) => {
              const field = event.currentTarget;
              const picked = Array.from(field.files ?? []);
              field.value = '';
              const reference = target.current;
              if (!picked.length || (reference && picked.length !== 1)) return;
              // Prefer the declared role over a filename guess, including
              // references introduced in the same unsaved Compose edit.
              const references: Destination[] = [];
              for (const file of files) {
                const kind = missingKind(file);
                if (kind) references.push({ path: file.path, kind });
                if (file.role === 'compose') {
                  const text = drafts.get(file.path)?.content ?? file.content;
                  if (text) references.push(...fileReferences(text));
                }
              }
              const items = await readWorkloadUploads(picked, {
                reference,
                references,
                replacing: false,
                git: false,
                managed: false,
                existing: drafts.size,
                fileLimit: 64,
              });
              if (input.current !== field) return;
              if (typeof items === 'string') setError(items);
              else {
                for (const item of items) {
                  const declared = references.find((entry) => entry.path === item.path);
                  if (declared && !reference && !isSopsDotenv(item.content)) item.kind = declared.kind;
                }
                add(items);
              }
            }}
          />
        )}
        {dialog && !disabledReason && (
          <WorkloadFileDialog
            host="linked"
            managed={false}
            environment={dialog === 'Environment'}
            others={reserved(dialog)}
            onClose={() => setDialog(undefined)}
            onSave={({ path }) => create({ path, kind: dialog })}
          />
        )}
        {error && (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        )}
      </>
    ),
    missingActions: active && missing && !disabledReason && (
      <>
        <Button type="button" size="sm" variant="outline" onClick={() => create({ path: active.path, kind: missing })}>
          <Plus /> Create file
        </Button>
        <Button type="button" size="sm" variant="outline" onClick={() => upload({ path: active.path, kind: missing })}>
          <Upload /> Upload file
        </Button>
      </>
    ),
  };
}
