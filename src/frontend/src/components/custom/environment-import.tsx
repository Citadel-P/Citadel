import { useState } from 'react';
import { ArrowRight, CircleAlert, CloudUpload, FileKey, LockKeyhole, TriangleAlert, Upload } from 'lucide-react';
import type { EnvironmentImport } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { MonacoEditor } from '@/lib/monaco';
import { cn } from '@/lib/utils';
import { parseAssignments, type Assignment, type Choice } from '@/lib/environment-import';

const pasteOptions = {
  ariaLabel: 'Or paste .env content',
  placeholder: 'LOG_LEVEL=info\nPORT=8080',
  lineNumbersMinChars: 3,
  tabFocusMode: true,
  links: false,
  quickSuggestions: false,
  suggestOnTriggerCharacters: false,
  suggest: { showWords: false },
};

const destinations = [
  { value: 'Variable', label: 'Variable' },
  {
    value: 'Secret',
    label: (
      <>
        <LockKeyhole className="mr-1 size-3" aria-hidden="true" />
        Secret
      </>
    ),
  },
  { value: 'Skip', label: 'Skip' },
];

export function EnvironmentImportDialog({
  mappings,
  bindings,
  pending,
  onChange,
}: {
  mappings: string[];
  bindings: string[];
  pending: EnvironmentImport[];
  onChange: (entries: EnvironmentImport[]) => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <div className="mb-2 flex flex-wrap items-center gap-2 text-xs">
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogTrigger asChild>
          <Button type="button" variant="outline" size="sm">
            <Upload />
            Import .env
          </Button>
        </DialogTrigger>
        {open && (
          <ImportContent
            mappings={mappings}
            bindings={bindings}
            stage={(entries) => {
              onChange(entries);
              setOpen(false);
            }}
          />
        )}
      </Dialog>
      {pending.length > 0 && (
        <>
          <span className="min-w-0 break-all">
            {pending.length} pending · {pending.map((e) => e.name).join(', ')}
          </span>
          <Button type="button" variant="ghost" size="xs" onClick={() => onChange([])}>
            Clear import
          </Button>
        </>
      )}
    </div>
  );
}

function ImportContent({
  mappings,
  bindings,
  stage,
}: {
  mappings: string[];
  bindings: string[];
  stage: (entries: EnvironmentImport[]) => void;
}) {
  const [rows, setRows] = useState<Assignment[]>([]);
  const [error, setError] = useState('');
  const [source, setSource] = useState('');
  const [dragging, setDragging] = useState(false);
  const [reading, setReading] = useState(false);

  async function readFile(files: FileList | null) {
    if (!files?.length || reading) return;
    if (files.length > 1) {
      setError('Choose one file at a time.');
      return;
    }
    const file = files[0];
    if (file.size > 256 * 1024) {
      setError('Choose a file up to 256 KiB.');
      return;
    }
    setReading(true);
    try {
      preview(new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer()));
    } catch {
      setError('Choose a UTF-8 text file.');
    } finally {
      setReading(false);
    }
  }

  function preview(input: string) {
    try {
      const parsed = parseAssignments(input, mappings, bindings);
      if (!parsed.length) throw new Error('No assignments found.');
      setRows(parsed);
      setSource('');
      setError('');
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not parse assignments.');
    }
  }
  const selected = rows.filter((r) => r.choice !== 'Skip');
  const reviewing = rows.length > 0;
  return (
    <DialogContent className="grid-cols-1 sm:max-w-2xl">
      <DialogHeader className="flex-row items-start gap-3">
        <span className="rounded-md border border-primary/20 bg-primary/5 p-2 text-primary">
          <FileKey className="size-5" aria-hidden="true" />
        </span>
        <div className="space-y-1">
          <DialogTitle>{reviewing ? 'Review import' : 'Import .env'}</DialogTitle>
          <DialogDescription>
            {reviewing
              ? 'Variables are visible. Secrets are encrypted when you save.'
              : 'Review each key before adding it to Bindings.'}
          </DialogDescription>
        </div>
      </DialogHeader>
      {!reviewing ? (
        <>
          <label
            className={cn(
              'flex cursor-pointer flex-col items-center gap-1 rounded-md border border-dashed py-5 text-center text-sm transition-colors hover:border-primary hover:bg-primary/5 focus-within:ring-2 focus-within:ring-ring/50 [&>span]:pointer-events-none',
              dragging ? 'border-primary bg-primary/10' : 'border-muted-foreground/40 bg-muted/30',
            )}
            onDragOver={(event) => {
              event.preventDefault();
              setDragging(true);
            }}
            onDragLeave={() => setDragging(false)}
            onDrop={(event) => {
              event.preventDefault();
              setDragging(false);
              void readFile(event.dataTransfer.files);
            }}>
            <input
              className="sr-only"
              aria-label="Upload environment file"
              type="file"
              disabled={reading}
              onChange={(event) => {
                void readFile(event.target.files);
                event.target.value = '';
              }}
            />
            <CloudUpload className="pointer-events-none mb-1 size-6 text-primary" aria-hidden="true" />
            <span className="font-medium">
              {reading ? (
                'Reading file…'
              ) : (
                <>
                  Drop your .env file here or <span className="text-primary">browse</span>
                </>
              )}
            </span>
            <span className="text-xs text-muted-foreground">UTF-8 · Up to 256 KiB and 100 keys</span>
          </label>
          <div className="min-w-0 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-sm font-medium">{pasteOptions.ariaLabel}</span>
              <span className="text-xs text-muted-foreground">One KEY=value per line</span>
            </div>
            <div className="h-44 overflow-hidden rounded-md border focus-within:ring-2 focus-within:ring-ring/50">
              <MonacoEditor
                language="key_value"
                options={pasteOptions}
                fillHeight
                minHeight={0}
                readOnly={reading}
                value={source}
                onValueChange={(text) => {
                  setSource(text);
                  setError('');
                }}
              />
            </div>
          </div>
        </>
      ) : (
        <>
          <div className="overflow-hidden rounded-md border">
            <div className="flex items-center justify-between border-b bg-muted/40 px-3 py-2 text-xs">
              <span className="font-medium">Keys ({rows.length})</span>
              <span className="text-muted-foreground" role="status">
                {selected.length} selected · {rows.length - selected.length} skipped
              </span>
            </div>
            <div className="max-h-[45vh] divide-y overflow-auto">
              {rows.map((row) => (
                <div key={row.line} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2.5">
                  <div className="min-w-0 flex-1 basis-44 text-sm">
                    <code className="break-all">{row.name}</code>
                    {row.warning && (
                      <p className="mt-1 flex items-center gap-1 text-xs text-status-warning-foreground">
                        <TriangleAlert className="size-3.5 shrink-0" aria-hidden="true" />
                        {row.warning} · line {row.line}
                      </p>
                    )}
                  </div>
                  <SegmentedControl
                    aria-label={'Destination for ' + row.name}
                    value={row.choice}
                    disabled={row.duplicate}
                    onValueChange={(choice) =>
                      setRows(rows.map((r) => (r === row ? { ...row, choice: choice as Choice } : r)))
                    }
                    options={destinations}
                  />
                </div>
              ))}
            </div>
          </div>
          {rows.some((row) => row.duplicate) && (
            <p className="text-xs text-muted-foreground">
              Duplicate keys are skipped. Remove duplicates in the source and start over to include them.
            </p>
          )}
          {rows.some((row) => row.warning === 'Replace mapping' || row.warning === 'Binding exists') && (
            <p className="text-xs text-muted-foreground">
              Selecting a conflicting key replaces its mapping and may override an inherited binding. Existing scoped
              bindings cannot be overwritten.
            </p>
          )}
        </>
      )}
      {error && (
        <p role="alert" className="flex items-center gap-2 text-sm text-status-danger-foreground">
          <CircleAlert className="size-4 shrink-0" aria-hidden="true" />
          {error}
        </p>
      )}
      <DialogFooter className="flex-row flex-wrap items-center justify-end">
        <span className="mr-auto flex items-center gap-1.5 text-xs text-muted-foreground max-sm:w-full">
          <LockKeyhole className="size-3.5 shrink-0" aria-hidden="true" />
          {reviewing ? 'Save the form to create bindings.' : 'The file itself stays on your device.'}
        </span>
        {reviewing ? (
          <>
            <Button variant="outline" type="button" onClick={() => setRows([])}>
              Start over
            </Button>
            <Button
              type="button"
              disabled={!selected.length}
              onClick={() =>
                stage(
                  selected.map(({ name, value, choice, warning }) => ({
                    name,
                    value,
                    secret: choice === 'Secret',
                    overrideInherited: !!warning,
                  })),
                )
              }>
              Stage {selected.length} {selected.length === 1 ? 'key' : 'keys'}
            </Button>
          </>
        ) : (
          <>
            <DialogClose asChild>
              <Button variant="outline" type="button">
                Cancel
              </Button>
            </DialogClose>
            <Button type="button" disabled={reading || !source.trim()} onClick={() => preview(source)}>
              Preview import <ArrowRight aria-hidden="true" />
            </Button>
          </>
        )}
      </DialogFooter>
    </DialogContent>
  );
}
