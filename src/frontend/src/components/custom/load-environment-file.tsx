import { useLayoutEffect, useRef, useState } from 'react';
import { Upload } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { isSopsDotenv } from '@/lib/compose-files';
import { containsCredential } from '@/lib/form-drafts';
import { AlertMessage } from './alert-message';

async function readAssignments(file: File, supportsSops: boolean) {
  const limit = supportsSops ? 512 : 256;
  if (file.size > limit * 1024) throw new Error(`Choose a file up to ${limit} KiB.`);
  let text: string;
  try {
    text = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
  } catch {
    throw new Error('Could not read the file. Choose a UTF-8 text file.');
  }
  if (text.includes('\0')) throw new Error('Choose a UTF-8 text file.');
  if (isSopsDotenv(text)) return { encrypted: true as const, path: file.name, content: text };
  if (file.size > 256 * 1024) throw new Error('Choose a file up to 256 KiB.');
  const lines = text.split(/\r\n?|\n/);
  const keys = new Set<string>();
  for (const [index, line] of lines.entries()) {
    const entry = line.trimStart();
    if (!entry || entry.startsWith('#')) continue;
    const key = /^([a-zA-Z_][a-zA-Z_0-9]*)\s*=/.exec(entry)?.[1];
    if (!key) throw new Error(`Expected KEY=value on line ${index + 1}.`);
    if (keys.has(key)) throw new Error(`Duplicate key on line ${index + 1}.`);
    keys.add(key);
  }
  if (!keys.size) throw new Error('The file has no assignments.');
  const flagged = lines.flatMap((line, index) => (containsCredential(line) ? [index + 1] : []));
  return { encrypted: false as const, lines, flagged, count: keys.size, name: file.name };
}

type Assignments = Awaited<ReturnType<typeof readAssignments>>;

export function LoadEnvironmentFile({
  value,
  onLoad,
  onEncrypted,
  encryptedOnly = false,
}: {
  value: string[];
  onLoad: (lines: string[]) => void;
  onEncrypted?: (file: { path: string; content: string }) => void;
  encryptedOnly?: boolean;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [reading, setReading] = useState(false);
  const [error, setError] = useState('');
  const [replacement, setReplacement] = useState<Extract<Assignments, { encrypted: false }>>();
  const hasEntries = value.some((line) => line.trim());
  // File reads may finish after a draft edit or a permission change.
  const latest = useRef({ hasEntries, onLoad, onEncrypted });
  useLayoutEffect(() => {
    latest.current = { hasEntries, onLoad, onEncrypted };
  }, [hasEntries, onLoad, onEncrypted]);

  async function load(file: File) {
    setError('');
    setReading(true);
    try {
      const contents = await readAssignments(file, !!onEncrypted);
      if (!input.current) return;
      if (contents.encrypted) {
        if (!onEncrypted || !latest.current.onEncrypted)
          throw new Error('You can’t load SOPS files here. Encrypted entries cannot be imported as plain variables.');
        latest.current.onEncrypted({ path: contents.path, content: contents.content });
        return;
      }
      if (encryptedOnly) throw new Error('Choose a SOPS-encrypted .env file.');
      if (latest.current.hasEntries || contents.flagged.length) setReplacement(contents);
      else latest.current.onLoad(contents.lines);
    } catch (error) {
      setError((error as Error).message);
    } finally {
      setReading(false);
    }
  }

  const flagged = replacement?.flagged ?? [];
  return (
    <>
      {error && (
        <span role="alert" className="text-xs text-destructive">
          {error}
        </span>
      )}
      <input
        ref={input}
        hidden
        type="file"
        aria-label={encryptedOnly ? 'Upload encrypted replacement' : 'Upload environment file'}
        disabled={reading}
        onChange={(event) => {
          const file = event.target.files?.[0];
          event.target.value = '';
          if (file) void load(file);
        }}
      />
      <Button type="button" variant="outline" size="sm" disabled={reading} onClick={() => input.current?.click()}>
        <Upload /> {encryptedOnly ? 'Replace encrypted file' : 'Load .env'}
      </Button>
      <Dialog
        open={!!replacement}
        onOpenChange={(open) => {
          if (!open) setReplacement(undefined);
        }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle icon={Upload}>
              {hasEntries ? 'Replace environment entries?' : 'Load environment file?'}
            </DialogTitle>
            <DialogDescription className="break-words">
              <bdi className="font-medium text-foreground [overflow-wrap:anywhere]">{replacement?.name}</bdi> contains{' '}
              {replacement?.count} {replacement?.count === 1 ? 'entry' : 'entries'}.{' '}
              {hasEntries && 'Loading it replaces everything in the editor, including unsaved changes.'}
            </DialogDescription>
          </DialogHeader>
          {flagged.length > 0 && (
            <div className="flex min-w-0 flex-col gap-3 text-sm">
              <AlertMessage type="warning" title="Possible credentials" defaultExpanded className="my-0">
                Review {flagged.length === 1 ? 'line' : 'lines'} {flagged.slice(0, 3).join(', ')}
                {flagged.length > 3 && ` and ${flagged.length - 3} more`}. Anyone with read access can see saved values.
                Browser drafts may also store them.
              </AlertMessage>
              <p>
                Store secrets in <strong className="font-medium">Bindings</strong> and reference them by name.
              </p>
              <code className="block rounded-md border bg-muted/40 px-3 py-2 text-xs break-all">
                {'DB_PASSWORD=${DB_PASSWORD}'}
              </code>
            </div>
          )}
          <DialogFooter>
            <DialogClose asChild>
              <Button type="button" variant="outline">
                Cancel
              </Button>
            </DialogClose>
            <Button
              type="button"
              onClick={() => {
                if (replacement) onLoad(replacement.lines);
                setReplacement(undefined);
              }}>
              {flagged.length ? 'Load anyway' : 'Replace entries'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
