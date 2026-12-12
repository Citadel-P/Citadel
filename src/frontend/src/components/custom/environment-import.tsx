import { useState } from 'react';
import { Upload } from 'lucide-react';
import type { EnvironmentImport } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Textarea } from '@/components/ui/textarea';
import { Input } from '@/components/ui/input';
import { parseAssignments, type Assignment, type Choice } from '@/lib/environment-import';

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
      <Button type="button" variant="outline" size="sm" onClick={() => setOpen(true)}>
        <Upload />
        Import .env
      </Button>
      {pending.length > 0 && (
        <>
          <span>
            {pending.length} pending · {pending.map((e) => e.name).join(', ')}
          </span>
          <Button type="button" variant="ghost" size="xs" onClick={() => onChange([])}>
            Clear import
          </Button>
        </>
      )}
      <Dialog open={open} onOpenChange={setOpen}>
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
  return (
    <DialogContent className="sm:max-w-2xl">
      <DialogHeader>
        <DialogTitle>Import .env</DialogTitle>
        <DialogDescription>
          Save creates scoped bindings and maps each selected key to itself. Variables are visible. Secrets are
          encrypted. The source file is discarded.
        </DialogDescription>
      </DialogHeader>
      {!rows.length ? (
        <>
          <Input
            aria-label="Upload environment file"
            type="file"
            onChange={async (event) => {
              const file = event.target.files?.[0];
              if (!file) return;
              event.target.value = '';
              if (file.size > 256 * 1024) {
                setError('Choose a file up to 256 KiB.');
                return;
              }
              try {
                preview(new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer()));
              } catch {
                setError('Choose a UTF-8 text file.');
              }
            }}
          />
          <Textarea
            aria-label="Paste assignments"
            placeholder="LOG_LEVEL=info"
            className="min-h-36 font-mono"
            autoComplete="off"
            spellCheck={false}
            value={source}
            onChange={(event) => setSource(event.target.value)}
          />
        </>
      ) : (
        <>
          <p className="text-sm text-muted-foreground">
            Selecting a conflict replaces its mapping and can shadow an inherited binding. Existing scoped bindings
            cannot be overwritten.
          </p>
          <div className="max-h-[45vh] overflow-auto rounded-md border">
            {rows.map((row) => (
              <div
                key={row.line}
                className="flex items-center justify-between gap-3 border-b p-3 text-sm last:border-0">
                <div className="min-w-0 break-all">
                  <code>{row.name} = ••••••</code>
                  {row.warning && (
                    <p className="text-xs text-muted-foreground">
                      {row.warning} · line {row.line}
                    </p>
                  )}
                </div>
                <select
                  className="rounded-md border bg-background p-1"
                  aria-label={'Destination for ' + row.name}
                  value={row.choice}
                  disabled={row.duplicate}
                  onChange={(e) =>
                    setRows(rows.map((r) => (r === row ? { ...row, choice: e.target.value as Choice } : r)))
                  }>
                  <option>Skip</option>
                  <option>Variable</option>
                  <option>Secret</option>
                </select>
              </div>
            ))}
          </div>
        </>
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      <DialogFooter>
        {rows.length ? (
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
              Stage {selected.length} keys
            </Button>
          </>
        ) : (
          <Button type="button" disabled={!source} onClick={() => preview(source)}>
            Preview import
          </Button>
        )}
      </DialogFooter>
    </DialogContent>
  );
}
