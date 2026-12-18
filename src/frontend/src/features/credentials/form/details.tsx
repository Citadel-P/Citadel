import { useState } from 'react';
import { Link } from 'react-router';
import { toast } from 'sonner';
import { AuthorizedCredentialView, CredentialMethod } from '@/api/generated/api.types';
import { useMutate, useRead } from '@/lib/hooks';
import { Dialog, DialogTitle, DialogTrigger, DialogContent, DialogDescription } from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { CredentialForm } from './form';

type Props = { resource: AuthorizedCredentialView };
export function Overview({ resource }: Props) {
  const [open, setOpen] = useState(false);
  return (
    <div className="grid gap-3 text-sm">
      <p className="break-all">
        {resource.usage} · {resource.method} · {resource.destination}
      </p>
      <p>
        {resource.configured ? 'Configured' : 'Missing material'} · Revision {resource.materialRevision} ·{' '}
        {resource.visibleUses} visible uses
      </p>
      <p>{resource.description}</p>
      {resource.canReplace && (
        <Dialog open={open} onOpenChange={setOpen}>
          <DialogTrigger asChild>
            <Button className="w-fit">Replace credential material</Button>
          </DialogTrigger>
          <DialogContent>
            <DialogTitle>Replace credential material</DialogTitle>
            <DialogDescription>
              {resource.name} · {resource.destination}
            </DialogDescription>
            <CredentialForm
              key={resource.rowVersion}
              mode="replace"
              resource={resource}
              onClose={() => setOpen(false)}
            />
          </DialogContent>
        </Dialog>
      )}
    </div>
  );
}
export function Usage({ resource }: Props) {
  const { data, isLoading, error } = useRead('getCredentialUsage', { id: resource.id });
  const { mutateAsync: testLogin } = useMutate('testCredential');
  const [pending, setPending] = useState(false);
  async function check(targetId: string) {
    setPending(true);
    try {
      await testLogin({ id: resource.id, data: { targetId } });
      toast.success(
        resource.usage === 'Git'
          ? 'Remote references are readable.'
          : 'Provider login succeeded. Push access was not tested.',
      );
    } catch {
      toast.error('Read check failed. Verify target access and authentication.');
    } finally {
      setPending(false);
    }
  }
  if (isLoading) return <p>Loading visible uses…</p>;
  if (error) return <p role="alert">Could not load visible uses.</p>;
  return (
    <ul className="grid gap-2">
      {!data?.data.length && <li>No visible uses</li>}
      {data?.data.map((item) => (
        <li key={item.id} className="flex flex-wrap items-center gap-3">
          <Link
            className="break-all underline"
            to={'/' + (item.resourceType === 'Registry' ? 'registries' : 'git-repos') + '/edit/' + item.id}>
            {item.name}
          </Link>
          {item.canWrite && resource.canUse && resource.method !== CredentialMethod.Custom && (
            <Button disabled={pending} variant="outline" onClick={() => check(item.id)}>
              Test read access
            </Button>
          )}
        </li>
      ))}
    </ul>
  );
}
export function Permissions({ resource }: Props) {
  return (
    <ul>
      {Object.entries({
        Read: resource.capabilities.canRead,
        Write: resource.capabilities.canWrite,
        Use: resource.canUse,
        Execute: resource.capabilities.canExecute,
        'Replace material': resource.canReplace,
      }).map(([name, value]) => (
        <li key={name}>
          {name} · {value ? 'Allowed' : 'Denied'}
        </li>
      ))}
    </ul>
  );
}
