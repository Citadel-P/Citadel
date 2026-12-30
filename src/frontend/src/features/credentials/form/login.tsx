import { useId, useRef, type ReactNode } from 'react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { ExternalLink, Upload } from 'lucide-react';
import { CredentialMethod as Method } from '@/api/generated/api.types';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';
import { Checkbox } from '@/components/ui/checkbox';
import { AlertMessage } from '@/components/custom/alert-message';

function TokenGuide({ href, children }: { href: string; children: string }) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noopener noreferrer"
      className="inline-flex items-center gap-1 text-foreground underline underline-offset-4 hover:text-primary">
      {children} <ExternalLink aria-hidden className="size-3" />
      <span className="sr-only">(opens in a new tab)</span>
    </a>
  );
}

const materialFields: Record<
  Method,
  { label: string; hint?: ReactNode; usernameHint?: string; usernamePlaceholder?: string }
> = {
  Infisical: {
    label: 'Client secret',
    hint: 'Use Universal Auth with read access to the selected environment and folders.',
    usernamePlaceholder: 'Client ID',
  },
  Doppler: { label: 'Service Token', hint: 'Use a read-only Service Token for one config.' },
  VaultKvV2: { label: 'Vault token', hint: 'Use a token with read access to the required KV v2 paths.' },
  Token: { label: 'Access token' },
  Basic: { label: 'Password' },
  SopsAge: {
    label: 'age identities',
    hint: 'Paste native age identities or upload your keys.txt, including comments. Up to 32 keys and 64 KiB.',
  },
  SshKey: { label: 'SSH private key', hint: 'Use an unencrypted private key.', usernamePlaceholder: 'git' },
  DockerHub: {
    label: 'Personal access token (PAT)',
    usernameHint: 'Enter the Docker ID of the account that created the token.',
    usernamePlaceholder: 'e.g. acmebot',
    hint: (
      <>
        To create a Docker Hub personal access token, follow the{' '}
        <TokenGuide href="https://docs.docker.com/security/for-developers/access-tokens/">
          official Docker Hub guide
        </TokenGuide>
        . Grant read access for pulls and write access for pushes.
      </>
    ),
  },
  GitHub: {
    label: 'Personal access token (classic)',
    usernamePlaceholder: 'e.g. octocat',
    usernameHint:
      'Enter the GitHub username of the account that created the token. The package owner can be different.',
    hint: (
      <>
        Use <code className="rounded bg-muted px-1 py-0.5 text-foreground">read:packages</code> to pull images or{' '}
        <code className="rounded bg-muted px-1 py-0.5 text-foreground">write:packages</code> to push images.{' '}
        <TokenGuide href="https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-with-a-personal-access-token-classic">
          GitHub documentation
        </TokenGuide>
      </>
    ),
  },
  Custom: { label: 'Password or access token' },
};

function LoginFieldLabel({
  id,
  label,
  hint,
  optional,
}: {
  optional?: boolean;
  id: string;
  label: string;
  hint?: ReactNode;
}) {
  return (
    <>
      <div className="flex items-center gap-1">
        <Label className="font-normal leading-5" htmlFor={id}>
          {label}
        </Label>
        {!optional && (
          <span aria-hidden className="text-sm text-destructive">
            *
          </span>
        )}
      </div>
      {hint && (
        <p id={`${id}-hint`} className="order-last text-xs leading-5 text-muted-foreground">
          {hint}
        </p>
      )}
    </>
  );
}

export function HttpConfirmation({ checked, onChange }: { checked: boolean; onChange: (value: boolean) => void }) {
  return (
    <AlertMessage defaultExpanded type="warning">
      <Label className="flex items-start gap-2 leading-5">
        <Checkbox className="mt-0.5" checked={checked} onCheckedChange={(value) => onChange(value === true)} />
        <span>I understand that HTTP sends credentials without encryption.</span>
      </Label>
    </AlertMessage>
  );
}

// Only the completion flag goes into FormBuilder. Neither login value belongs in a draft or preview.
export function LoginFields({
  method,
  usernameRef,
  secretRef,
  onReady,
  optional = false,
}: {
  method: Method;
  usernameRef: React.RefObject<HTMLInputElement | null>;
  secretRef: React.RefObject<HTMLInputElement | HTMLTextAreaElement | null>;
  optional?: boolean;
  onReady: (ready: boolean, uploaded?: boolean) => void;
}) {
  const { label, hint, usernameHint, usernamePlaceholder } = materialFields[method];
  const usernameId = useId();
  const materialId = useId();
  const upload = useRef<HTMLInputElement>(null);
  const inputRevision = useRef(0);
  const age = method === Method.SopsAge;
  const material = {
    id: materialId,
    name: 'material',
    'aria-describedby': hint ? `${materialId}-hint` : undefined,
    required: !optional,
    ref: (node: HTMLInputElement | HTMLTextAreaElement | null) => {
      secretRef.current = node;
    },
  };
  const hasUsername = !age && method !== Method.Doppler && method !== Method.VaultKvV2 && method !== Method.Token;
  return (
    <div
      className="grid min-w-0 gap-4"
      onChange={() =>
        onReady(Boolean(secretRef.current?.value.trim() && (!hasUsername || usernameRef.current?.value.trim())))
      }>
      {hasUsername && (
        <div className="grid gap-2">
          <LoginFieldLabel
            id={usernameId}
            label={method === Method.Infisical ? 'Client ID' : 'Login username'}
            hint={usernameHint}
          />
          <Input
            id={usernameId}
            type={method === Method.Infisical ? 'password' : 'text'}
            aria-describedby={usernameHint ? `${usernameId}-hint` : undefined}
            className="h-(--control-height) max-w-lg"
            ref={usernameRef}
            autoComplete="off"
            name="login"
            required
            placeholder={usernamePlaceholder ?? 'Username'}
          />
        </div>
      )}
      <div className="grid gap-2">
        <LoginFieldLabel
          optional={optional}
          id={materialId}
          label={optional ? 'Vault token (leave blank to keep)' : label}
          hint={hint}
        />
        {age && (
          <>
            <Button
              className="justify-self-start"
              variant="outline"
              type="button"
              onClick={() => upload.current?.click()}>
              <Upload aria-hidden />
              Upload keys.txt
            </Button>
            <input
              ref={upload}
              type="file"
              hidden
              onChange={async (event) => {
                const file = event.target.files?.[0];
                const attempt = ++inputRevision.current;
                event.target.value = '';
                const field = secretRef.current;
                if (!file || !field) return;
                // Discard the previous key before the change event reaches the
                // form. A pending or rejected file must never save that key.
                field.value = '';
                if (file.size > 65536) {
                  toast.error('Use a keys.txt file of at most 64 KiB.');
                  return;
                }
                try {
                  const identities = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
                  if (
                    attempt !== inputRevision.current ||
                    field !== secretRef.current ||
                    !field.isConnected ||
                    field.matches(':disabled')
                  )
                    return;
                  field.value = identities;
                  onReady(Boolean(identities.trim()), true);
                } catch {
                  if (attempt === inputRevision.current && field === secretRef.current && field.isConnected)
                    toast.error('Could not read the age identities. Choose a UTF-8 keys.txt file.');
                }
              }}
            />
          </>
        )}
        {method === Method.SshKey || age ? (
          <Textarea
            {...material}
            className="min-h-36 font-mono text-xs"
            onInput={() => {
              inputRevision.current++;
            }}
            placeholder={
              age ? 'AGE-SECRET-KEY-1…' : '-----BEGIN OPENSSH PRIVATE KEY-----\n...\n-----END OPENSSH PRIVATE KEY-----'
            }
            autoComplete="off"
            spellCheck={false}
            rows={6}
          />
        ) : (
          <Input
            {...material}
            className="h-(--control-height) max-w-lg"
            type="password"
            autoComplete="new-password"
            placeholder={method === Method.GitHub || method === Method.DockerHub ? 'Personal access token' : undefined}
          />
        )}
      </div>
    </div>
  );
}
