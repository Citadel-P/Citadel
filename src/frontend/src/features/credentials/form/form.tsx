import { useWorkloadDraft } from '@/lib/use-workload-draft';
import { AlertMessage } from '@/components/custom/alert-message';
import { useState } from 'react';
import { useNavigate } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { useMutate } from '@/lib/hooks';
import { Label } from '@/components/ui/label';
import { AuthorizedCredentialView, CredentialMethod as Method, CredentialView } from '@/api/generated/api.types';
import { FieldInput, FieldSelect, FieldTextArea, formSectionItemClass } from '@/components/custom/form-builder';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { ResourceTagSelector } from '@/features/tags/components';
import { invalidateCredentials } from '../queries';

export const methods = {
  Git: [Method.Token, Method.Basic, Method.SshKey],
  Registry: [Method.DockerHub, Method.GitHub, Method.Custom],
};
export type Usage = keyof typeof methods;
const labels = {
  Token: 'Access token',
  Basic: 'Username and password',
  SshKey: 'SSH private key',
  DockerHub: 'Docker Hub',
  GitHub: 'GitHub Container Registry',
  Custom: 'Custom registry',
};
export function fixedHost(method: Method) {
  return method === Method.DockerHub ? 'docker.io' : method === Method.GitHub ? 'ghcr.io' : undefined;
}

type Props = {
  inline?: boolean;
  mode: 'add' | 'edit' | 'replace';
  resource?: AuthorizedCredentialView;
  disabled?: boolean;
  usage?: Usage;
  method?: Method;
  destination?: string;
  onCreated?: (value: CredentialView) => void;
  onClose?: () => void;
};

function CredentialSection({
  title,
  compact,
  children,
}: {
  title: string;
  compact: boolean;
  children: React.ReactNode;
}) {
  if (compact) return <>{children}</>;
  return (
    <section className="flex min-w-0 flex-col gap-5">
      <h2 className="text-base font-semibold tracking-tight">{title}</h2>
      <div className={formSectionItemClass}>
        <div className="grid min-w-0 max-w-xl gap-4">{children}</div>
      </div>
    </section>
  );
}

// The secret stays in an uncontrolled field. FormShell retains the last saved value for
// previews, and a mutation would retain its variables after the request completes.
export function CredentialForm(props: Props) {
  const { mode, resource, disabled, onClose, onCreated } = props;
  const compact = mode !== 'add' || !!props.inline;
  const [usage, setUsage] = useState<Usage>(props.usage ?? 'Git');
  const [method, setMethod] = useState(resource?.method ?? props.method ?? methods[usage][0]);
  const [host, setHost] = useState(resource?.destination ?? props.destination ?? '');
  const [editedName, setName] = useState<string>();
  const [editedDescription, setDescription] = useState<string>();
  const { original, stale } = useWorkloadDraft(
    resource?.id,
    { rowVersion: resource?.rowVersion, resource },
    mode === 'replace' || editedName !== undefined || editedDescription !== undefined,
  );
  const name = editedName ?? original.resource?.name ?? '';
  const description = editedDescription ?? original.resource?.description ?? '';
  function resetEdits() {
    setName(undefined);
    setDescription(undefined);
  }
  const [tagIds, setTags] = useState<string[]>([]);
  const [pending, setPending] = useState(false);
  const { savePrivate: create } = useMutate('createCredential');
  const { savePrivate: replace } = useMutate('replaceCredentialMaterial');
  const { mutateAsync: update } = useMutate('updateCredential');
  const client = useQueryClient();
  const navigate = useNavigate();
  const destination = fixedHost(method) ?? host;
  const choices = methods[usage].filter((item) => !props.destination?.startsWith('http') || item !== Method.SshKey);
  const save = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    event.stopPropagation();
    if (disabled || pending || stale) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const material = { username: fields.get('login')?.toString(), secret: String(fields.get('material') ?? '') };
    setPending(true);
    try {
      const result = resource
        ? mode === 'replace'
          ? await replace({ id: resource.id, data: { rowVersion: resource.rowVersion, material } })
          : await update({ id: resource.id, data: { name, description, rowVersion: resource.rowVersion } })
        : await create({ data: { name, description, method, destination, tagIds, material } });
      form.reset();
      await invalidateCredentials(client, [result.data.id]);
      if (mode === 'edit') resetEdits();
      toast.success(mode === 'replace' ? 'Credential material replaced' : 'Credential saved');
      // Esc or navigation may have dismissed the form while the request was in flight.
      if (mode === 'add' && !form.isConnected) return;
      if (onCreated) onCreated(result.data);
      else if (onClose) onClose();
      else if (!resource) navigate('/credentials/edit/' + result.data.id);
    } catch {
      // The shared request handler reports validation and permission failures.
    } finally {
      setPending(false);
    }
  };
  return (
    <form onSubmit={save} autoComplete="off">
      {stale && !pending && (
        <AlertMessage type="warning" title="Credential changed">
          {mode === 'replace' ? (
            'Close and reopen the dialog to replace the current material.'
          ) : (
            <>
              Copy your edits before reloading the latest version.
              <Button type="button" variant="outline" onClick={resetEdits}>
                Reload credential
              </Button>
            </>
          )}
        </AlertMessage>
      )}
      <fieldset
        disabled={disabled || pending || stale}
        className={compact ? 'grid min-w-0 max-w-xl gap-4 text-sm' : 'flex min-w-0 flex-col gap-6 text-sm'}>
        {mode === 'replace' ? (
          <p>
            Replacing this login affects future operations on every linked resource. You can see {resource?.visibleUses}{' '}
            uses. Other uses may be hidden.
          </p>
        ) : (
          <>
            {!resource && (
              <CredentialSection title="Destination and access" compact={compact}>
                {!props.usage && (
                  <Label className="grid gap-2">
                    Usage
                    <FieldSelect
                      value={usage}
                      options={Object.keys(methods).map((value) => ({ value, label: value }))}
                      onChange={(value) => {
                        const next = value as Usage;
                        setUsage(next);
                        setMethod(methods[next][0]);
                        setHost('');
                      }}
                    />
                  </Label>
                )}
                {props.method ? (
                  <p>{labels[method]}</p>
                ) : (
                  <Label className="grid gap-2">
                    Method
                    <FieldSelect
                      value={method}
                      options={choices.map((value) => ({ value, label: labels[value] }))}
                      onChange={(value) => setMethod(value as Method)}
                    />
                  </Label>
                )}
                {!props.destination && (
                  <Label className="grid gap-2">
                    Destination
                    <Input
                      required
                      value={destination}
                      readOnly={!!fixedHost(method) || !!props.destination}
                      onChange={(e) => setHost(e.target.value)}
                      placeholder={
                        method === Method.SshKey
                          ? 'ssh://git.example.com:2222'
                          : usage === 'Git'
                            ? 'https://git.example.com'
                            : 'registry.example.com:5000'
                      }
                    />
                  </Label>
                )}
                {destination.trim().startsWith('http:') && (
                  <Label className="flex items-start gap-2">
                    <input type="checkbox" required /> I understand that HTTP sends credentials without encryption.
                  </Label>
                )}
                <p className="break-all text-muted-foreground">
                  Only for {destination || 'the specified destination'} and its port.{' '}
                  {usage === 'Registry' && 'Set the image namespace on the Registry.'}
                </p>
              </CredentialSection>
            )}
            <CredentialSection title="Credential details" compact={compact}>
              <Label className="grid gap-2">
                Name
                <FieldInput value={name} onChange={setName} />
              </Label>
              <p className="text-muted-foreground">Use 3 to 64 letters, digits, hyphens or underscores.</p>
              <Label className="grid gap-2">
                Description
                <FieldTextArea value={description} onChange={setDescription} />
              </Label>
              {!resource && (
                <div>
                  Tags
                  <ResourceTagSelector value={tagIds} onChange={setTags} />
                </div>
              )}
            </CredentialSection>
          </>
        )}
        {mode !== 'edit' && !disabled && (
          <CredentialSection title="Login" compact={compact}>
            <div className="grid min-w-0 gap-4" key={method}>
              {method !== Method.Token && (
                <Label className="grid gap-2">
                  Login username
                  <Input autoComplete="off" name="login" required />
                </Label>
              )}
              {method === Method.SshKey ? (
                <Label className="grid gap-2">
                  Unencrypted SSH private key
                  <textarea
                    className="w-full rounded-md border bg-background p-2 font-mono"
                    autoComplete="off"
                    spellCheck={false}
                    rows={6}
                    name="material"
                    required
                  />
                </Label>
              ) : (
                <Label className="grid gap-2">
                  {method === Method.Basic || method === Method.Custom ? 'Password' : 'Access token'}
                  <Input name="material" type="password" autoComplete="new-password" required />
                </Label>
              )}
            </div>
          </CredentialSection>
        )}
        {!disabled && (
          <div className="flex flex-wrap gap-2">
            <Button type="submit" disabled={!name.trim() || !destination.trim()}>
              {mode === 'replace' ? 'Replace credential material' : resource ? 'Save' : 'Create credential'}
            </Button>
            {onClose && (
              <Button type="button" variant="outline" onClick={onClose}>
                Cancel
              </Button>
            )}
          </div>
        )}
      </fieldset>
    </form>
  );
}
