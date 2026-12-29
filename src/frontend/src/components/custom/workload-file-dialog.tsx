import { CitadelIcons } from '@/lib/icons';
import { useId, useState } from 'react';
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
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';

type Location = { path: string; target?: string };

function overlaps(a: string, b: string) {
  return a === b || a.startsWith(b + '/') || b.startsWith(a + '/');
}

export function fileLocationError({ path, target }: Location, others: Location[], composePath = 'compose.yml') {
  const valid = (name: string) =>
    !/[\\:$]/.test(name) &&
    name.split('/').every((part) => part.trim() === part && !['', '.', '..', '.git', '.citadel'].includes(part));
  if (!valid(path)) return 'Enter a relative path such as config/app.json.';
  if (target === undefined) {
    if (overlaps(path, composePath)) return `The path ${composePath} is reserved for the Compose file.`;
    if (others.some((f) => overlaps(f.path, path))) return 'Choose a unique path that does not overlap another file.';
  } else {
    if (others.some((f) => f.path === path)) return 'Choose a unique filename.';
    if (!target.startsWith('/') || !valid(target.slice(1)))
      return 'Enter an absolute destination such as /etc/app/config.json.';
    if (others.some((f) => f.target && overlaps(f.target, target)))
      return 'Choose a destination that does not overlap another file.';
  }
}

export function WorkloadFileDialog({
  initial,
  environment,
  managed,
  host,
  others,
  onSave,
  onClose,
}: {
  initial?: Location;
  environment: boolean;
  managed: boolean;
  host?: boolean;
  others: Location[];
  onSave: (location: Location) => void;
  onClose: () => void;
}) {
  const id = useId();
  const [path, setPath] = useState(
    initial?.path ?? (environment && !others.some((f) => f.path === '.env') ? '.env' : ''),
  );
  const [target, setTarget] = useState(initial?.target);
  const location = managed ? { path, target: target ?? '/etc/' + path } : { path };
  const error = fileLocationError(location, others, host ? 'compose.yaml' : 'compose.yml');
  const [submitted, setSubmitted] = useState(false);
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.Config}>
            {initial
              ? managed
                ? 'Edit file location'
                : 'Rename file'
              : environment
                ? 'New environment file'
                : 'New configuration file'}
          </DialogTitle>
          <DialogDescription>
            {initial && !managed
              ? 'Update any Compose references to the new path before saving the Stack.'
              : host
                ? 'Use a path relative to the project directory. Citadel writes this file to the Docker host when you create the Stack.'
                : environment
                  ? 'This file is private. Choose a path relative to the project directory.'
                  : managed
                    ? 'The container receives a read-only file. Use Secrets for sensitive values.'
                    : 'Anyone who can read the Stack can read this file. Use a private environment file for credentials.'}
          </DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            event.stopPropagation();
            setSubmitted(true);
            if (!error) onSave(location);
          }}>
          <div className="grid grid-cols-1 gap-2">
            <Label htmlFor={id}>{managed ? 'Filename' : 'Relative file path'}</Label>
            <Input
              id={id}
              autoComplete="off"
              placeholder={environment ? 'env/web.env' : 'app.json'}
              value={path}
              onChange={(event) => setPath(event.target.value)}
            />
          </div>
          {managed && (
            <div className="grid grid-cols-1 gap-2">
              <Label htmlFor={id + '-target'}>Container destination</Label>
              <Input id={id + '-target'} value={location.target} onChange={(event) => setTarget(event.target.value)} />
            </div>
          )}
          {submitted && error && (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          )}
          <DialogFooter>
            <DialogClose asChild>
              <Button type="button" variant="outline">
                Cancel
              </Button>
            </DialogClose>
            <Button type="submit">{initial ? (managed ? 'Update location' : 'Rename') : 'Create file'}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
