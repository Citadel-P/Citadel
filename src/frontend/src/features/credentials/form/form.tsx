import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { ChevronDown, ClipboardList, Link2, LoaderCircle, LogIn, Plug, RefreshCw, Shield, Tags } from 'lucide-react';
import { useNavigate } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { AuthorizedCredentialView, CredentialMethod as Method, CredentialView } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import { DescribedSelect } from '@/components/custom/described-select';
import {
  defineField,
  defineGroupField,
  defineRowField,
  defineSection,
  FieldInput,
  FieldTextArea,
  FormShell,
  type SectionItemConfig,
} from '@/components/custom/form-builder';
import { MarkdownDescriptionEditor } from '@/components/custom/markdown-description';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog';
import { CitadelIcons } from '@/lib/icons';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { SopsInstallControl, useSopsAvailability } from '@/features/instance/tools';
import { ResourceTagSelector } from '@/features/tags/components';
import { useMutate } from '@/lib/hooks';
import { ownsErrorFeedback } from '@/lib/action-feedback';
import { notifyRequestError } from '@/lib/request-error';
import { useWorkloadDraft } from '@/lib/use-workload-draft';
import {
  fixedHost,
  methodIcons,
  methodLabels,
  methods,
  usageLabel,
  usageOption,
  usageOptions,
  type Usage,
} from '../methods';
import { invalidateCredentials } from '../queries';
import { Authentication, LinkedResources } from './details';
import { HttpConfirmation, LoginFields } from './login';

type Props = {
  disabled?: boolean;
  usage?: Usage;
  method?: Method;
  destination?: string;
  onCreated?: (value: CredentialView) => void;
  onClose?: () => void;
} & (
  | { mode: 'add'; inline?: boolean; resource?: never }
  | { mode: 'edit' | 'replace'; inline?: never; resource: AuthorizedCredentialView }
);

type Fields = {
  name: string;
  description: string;
  tagIds: string[];
  usage: Usage;
  method: Method;
  destination: string;
  confirmed: boolean;
  mountPath: string;
  project: string;
  environment: string;
  config: string;
  redirect: boolean;
  loginReady: boolean;
};

type FormValues = Partial<Fields & Pick<AuthorizedCredentialView, 'visibleUses'>>;

// A draft may restore settings, but never a login or consent to send it over HTTP.
function credentialDraft(value: FormValues): FormValues {
  const draft: FormValues = {};
  for (const key of ['name', 'description', 'mountPath', 'project', 'environment', 'config'] as const) {
    if (typeof value[key] === 'string') draft[key] = value[key];
  }
  if (Array.isArray(value.tagIds)) draft.tagIds = value.tagIds.filter((id) => typeof id === 'string');
  // An age identity has no destination or provider settings to restore.
  if (value.method === Method.SopsAge) return { ...draft, usage: 'SecretProvider', method: Method.SopsAge };
  if (typeof value.usage === 'string' && Object.hasOwn(methods, value.usage)) draft.usage = value.usage;
  if (value.method && methods[draft.usage ?? 'Git'].includes(value.method)) {
    draft.method = value.method;
  }
  // Credentials, query strings and fragments are invalid in credential destinations.
  const fixed = draft.method && fixedHost(draft.method);
  if (fixed) draft.destination = fixed;
  else if (typeof value.destination === 'string' && !/[@?#]/.test(value.destination)) {
    draft.destination = value.destination;
  }
  return draft;
}

const nameHint = 'Use 3 to 64 letters, digits, hyphens or underscores.';
const validName = (value: string) => /^[a-zA-Z0-9_-]{3,64}$/.test(value);
export const validateCredentialName = (value: string) => (validName(value) ? null : nameHint);
export const validateCredentialDescription = (value: string) =>
  [...value].length > 600 ? 'Use up to 600 characters.' : null;

function ReplaceCredential({ resource }: { resource: AuthorizedCredentialView }) {
  const [open, setOpen] = useState(false);
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      {resource.method === Method.SopsAge ? (
        <SopsInstallControl onReady={() => setOpen(true)}>Replace credential material</SopsInstallControl>
      ) : (
        <DialogTrigger asChild>
          <Button type="button" size="sm" variant="outline">
            <RefreshCw aria-hidden />
            Replace credential material
          </Button>
        </DialogTrigger>
      )}
      <DialogContent>
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.Credential}>Replace credential material</DialogTitle>
          <DialogDescription>
            {[
              resource.name,
              methodLabels[resource.method],
              resource.destination,
              resource.project,
              resource.environment,
              resource.config,
            ]
              .filter(Boolean)
              .join(' · ')}
          </DialogDescription>
        </DialogHeader>
        <CredentialForm mode="replace" resource={resource} onClose={() => setOpen(false)} />
      </DialogContent>
    </Dialog>
  );
}

export function CredentialForm(props: Props) {
  const { mode, resource, disabled, onClose, onCreated } = props;
  const [update, setUpdate] = useState<Partial<Fields>>({});
  const { original: base, stale } = useWorkloadDraft(
    resource?.id,
    { rowVersion: resource?.rowVersion, resource },
    mode === 'replace',
  );
  const original = useMemo<Fields>(() => {
    const usage = props.usage ?? usageOption(base.resource?.usage)?.value ?? 'Git';
    const method = base.resource?.method ?? props.method ?? methods[usage][0];
    return {
      usage,
      method,
      name: base.resource?.name ?? '',
      description: base.resource?.description ?? '',
      destination: base.resource?.destination ?? fixedHost(method) ?? props.destination ?? '',
      tagIds: [],
      project: base.resource?.project ?? '',
      environment: base.resource?.environment ?? '',
      config: base.resource?.config ?? '',
      mountPath: base.resource?.mountPath ?? 'secret',
      redirect: false,
      confirmed: false,
      loginReady: false,
    };
  }, [base.resource, props.usage, props.method, props.destination]);
  const current = { ...original, ...update };
  const { usage, method, destination } = current;
  const showSops = mode === 'add' && !props.inline && usage === 'SecretProvider';
  const sops = mode === 'add' && method === Method.SopsAge;
  const availability = useSopsAvailability(showSops || sops);
  const tool = availability.isError ? undefined : availability.data?.data;
  // Login material lives only in the input. Discard its completion flag when
  // the field unmounts, even if the same method becomes available again.
  if (current.loginReady && (disabled || (sops && !tool?.ready))) setUpdate({ ...update, loginReady: false });
  const sopsHint = availability.isError
    ? 'Could not check SOPS availability.'
    : !tool
      ? 'Checking SOPS availability…'
      : tool.canManage
        ? 'Install SOPS in Administration → Instance → Tools.'
        : 'Ask an administrator to install SOPS.';
  const vault = method === Method.VaultKvV2;
  const infisical = method === Method.Infisical;
  const doppler = method === Method.Doppler;
  const provider = vault || infisical || doppler;
  const scopeReady = vault
    ? !!current.mountPath.trim()
    : infisical
      ? !!(current.project.trim() && current.environment.trim())
      : doppler
        ? !!(current.project.trim() && current.config.trim())
        : true;
  const revision = useRef(0);
  useEffect(
    () => () => {
      revision.current++;
    },
    [
      method,
      destination,
      current.mountPath,
      current.project,
      current.environment,
      current.config,
      resource?.rowVersion,
      resource?.canUse,
      disabled,
      stale,
    ],
  );
  const redirect =
    vault && mode === 'replace' && (destination !== resource.destination || current.mountPath !== resource.mountPath);
  const optional = redirect && destination === resource?.destination;
  const http = destination.trim().startsWith('http:');
  const choices = showSops
    ? [...methods.SecretProvider, ...methods.Sops]
    : methods[usage].filter((item) => !props.destination?.startsWith('http') || item !== Method.SshKey);
  const usernameRef = useRef<HTMLInputElement>(null);
  const secretRef = useRef<HTMLInputElement | HTMLTextAreaElement>(null);
  const [pending, setPending] = useState(false);
  const [testing, setTesting] = useState(false);
  const [partialLogin, setPartialLogin] = useState(false);
  const probe = useMutate('testSecretProviderConnection', ownsErrorFeedback);
  const { savePrivate: create } = useMutate('createCredential');
  const { savePrivate: replace } = useMutate('replaceCredentialMaterial');
  const client = useQueryClient();
  const navigate = useNavigate();

  async function save({
    name,
    description,
    tagIds,
    method,
    destination,
    mountPath,
    project,
    environment,
    config,
  }: Fields) {
    const field = secretRef.current;
    const login = usernameRef.current;
    setPending(true);
    try {
      const material = { username: login?.value, secret: field?.value ?? '' };
      const result =
        mode === 'replace'
          ? await replace({
              id: resource.id,
              data: {
                rowVersion: resource.rowVersion,
                material: optional && !material.secret ? undefined : material,
                ...(vault ? { destination, mountPath, confirmRedirect: redirect && current.redirect } : {}),
              },
            })
          : await create({
              data: {
                name,
                description,
                method,
                destination: method === Method.SopsAge ? '' : destination,
                project: infisical || doppler ? project : undefined,
                environment: infisical ? environment : undefined,
                config: doppler ? config : undefined,
                mountPath: vault ? mountPath : undefined,
                tagIds,
                material,
              },
            });
      if (field) field.value = '';
      if (login) login.value = '';
      await invalidateCredentials(client, [result.data.id]);
      toast.success(mode === 'replace' ? 'Credential material replaced' : 'Credential saved');
      if (mode === 'add' && !field?.isConnected) return;
      if (onCreated) onCreated(result.data);
      else if (onClose) onClose();
      else if (!resource) navigate('/credentials/edit/' + result.data.id);
    } finally {
      setPending(false);
    }
  }

  const blocked = disabled || pending || stale || testing;
  async function testConnection() {
    const button = secretRef.current;
    const attempt = ++revision.current;
    const material = { username: usernameRef.current?.value, secret: button?.value ?? '' };
    const scope = infisical
      ? { method: 'Infisical' as const, destination, project: current.project, environment: current.environment }
      : doppler
        ? { method: 'Doppler' as const, project: current.project, config: current.config }
        : { method: 'VaultKvV2' as const, destination, mountPath: current.mountPath };
    setTesting(true);
    try {
      const response = await probe.savePrivate({
        data: !resource
          ? { kind: 'New', scope, material }
          : !material.secret && !material.username
            ? { kind: 'Stored', credentialId: resource.id }
            : { kind: 'Replacement', credentialId: resource.id, material, vaultScope: vault ? scope : undefined },
      });
      if (attempt !== revision.current || (button && !button.isConnected)) return;
      if (response.data.success) toast.success(response.data.message);
      else toast.error(response.data.message);
    } catch (error) {
      if (attempt === revision.current) notifyRequestError(error, { title: 'Connection test failed' });
    } finally {
      setTesting(false);
    }
  }
  const methodSelect = (set: (patch: Partial<Fields>) => void) => (
    <DescribedSelect<Method>
      aria-label="Method"
      id={props.inline ? 'inline-credential-method' : undefined}
      className="w-full"
      value={method}
      disabled={blocked}
      options={choices.map((value) => ({
        value,
        label: methodLabels[value],
        icon: methodIcons[value],
        disabled: value === Method.SopsAge && !tool?.ready,
        description: value === Method.SopsAge ? (tool?.ready ? 'Decrypt environment files.' : sopsHint) : undefined,
      }))}
      onValueChange={(next) => {
        if (next === method) return;
        const keepOrigin = usage === 'Git' && next !== Method.SshKey && method !== Method.SshKey;
        set({
          usage,
          method: next,
          project: '',
          environment: '',
          config: '',
          mountPath: 'secret',
          destination: fixedHost(next) ?? (keepOrigin ? destination : ''),
          confirmed: false,
          loginReady: false,
        });
      }}
    />
  );
  const scopeId = useId();
  const destinationInput = (set: (patch: Partial<Fields>) => void) => (
    <div className="grid gap-3">
      <FieldInput
        id={props.inline ? 'inline-credential-destination' : undefined}
        value={destination}
        readOnly={!!fixedHost(method)}
        onChange={(v) => set({ destination: v, confirmed: false, redirect: false })}
        placeholder={
          infisical
            ? 'https://app.infisical.com'
            : vault
              ? 'https://vault.example.com'
              : method === Method.SshKey
                ? 'ssh://git.example.com:2222'
                : usage === 'Git'
                  ? 'https://git.example.com'
                  : 'registry.example.com:5000'
        }
      />
      {(infisical || doppler) && (
        <>
          <div className="grid gap-2">
            <Label className="font-normal leading-5" htmlFor={scopeId + '-project'}>
              {infisical ? 'Project ID' : 'Project'}
            </Label>
            <Input
              id={scopeId + '-project'}
              className="h-(--control-height) max-w-lg"
              required
              value={current.project}
              onChange={(event) => set({ project: event.target.value })}
            />
          </div>
          <div className="grid gap-2">
            <Label className="font-normal leading-5" htmlFor={scopeId + '-target'}>
              {infisical ? 'Environment slug' : 'Config'}
            </Label>
            <Input
              id={scopeId + '-target'}
              className="h-(--control-height) max-w-lg"
              required
              value={infisical ? current.environment : current.config}
              onChange={(event) =>
                set(infisical ? { environment: event.target.value } : { config: event.target.value })
              }
            />
          </div>
        </>
      )}
      {vault && (props.inline || mode === 'replace') && (
        <div className="grid gap-2">
          <Label className="font-normal leading-5" htmlFor="vault-mount">
            Mount path
          </Label>
          <Input
            id="vault-mount"
            className="h-(--control-height) max-w-lg"
            value={current.mountPath}
            placeholder="secret"
            aria-describedby="vault-mount-help"
            onChange={(event) => set({ mountPath: event.target.value, redirect: false })}
          />
          <p id="vault-mount-help" className="text-xs text-muted-foreground">
            KV v2 mount only. Leave out /v1 and /data.
          </p>
        </div>
      )}
      {http && <HttpConfirmation checked={current.confirmed} onChange={(confirmed) => set({ confirmed })} />}
    </div>
  );
  const testButton = provider && (
    <Button
      className={props.inline ? 'mr-auto max-[29rem]:w-full' : 'mt-2'}
      type="button"
      size="sm"
      variant="outline"
      disabled={
        blocked ||
        !destination.trim() ||
        !scopeReady ||
        (!current.loginReady && (partialLogin || !resource?.canUse || redirect)) ||
        (http && !current.confirmed)
      }
      onClick={() => void testConnection()}>
      {props.inline && (testing ? <LoaderCircle aria-hidden className="animate-spin" /> : <Plug aria-hidden />)}
      Test connection
    </Button>
  );
  const loginFields = (set: (patch: Partial<Fields>) => void) => (
    <>
      <LoginFields
        optional={optional}
        key={method}
        method={method}
        usernameRef={usernameRef}
        secretRef={secretRef}
        onReady={(loginReady, uploaded) => {
          revision.current++;
          if (mode === 'replace') {
            setPartialLogin(!loginReady && Boolean(usernameRef.current?.value || secretRef.current?.value));
          }
          if (uploaded || loginReady !== current.loginReady) set({ loginReady });
        }}
      />
      {!props.inline && testButton}
    </>
  );
  const canSubmit =
    mode === 'edit' ||
    ((!sops || tool?.ready) &&
      scopeReady &&
      (!redirect || current.redirect) &&
      (current.loginReady || optional) &&
      (!http || current.confirmed));

  if (props.inline && sops && !tool?.ready)
    return availability.isLoading ? (
      <span role="status">Checking SOPS…</span>
    ) : (
      <SopsInstallControl>Check SOPS availability</SopsInstallControl>
    );

  if (mode === 'replace' || props.inline) {
    const Icon = methodIcons[method];
    const descriptionError = props.inline && validateCredentialDescription(current.description);
    const submitDisabled =
      blocked ||
      !canSubmit ||
      !validName(current.name) ||
      (method !== Method.SopsAge && !destination.trim()) ||
      !!descriptionError;
    const set = (patch: Partial<Fields>) => setUpdate((prev) => ({ ...prev, ...patch }));
    return (
      <form
        className={props.inline ? 'flex min-h-0 flex-col [&_input]:max-w-full' : 'grid gap-4'}
        autoComplete="off"
        onSubmit={(event) => {
          event.preventDefault();
          event.stopPropagation();
          if (!submitDisabled)
            void save(current).catch(() => {
              /* The request handler reports failures. */
            });
        }}>
        <DialogBody>
          {stale && !pending && (
            <AlertMessage defaultExpanded type="warning" title="Credential changed">
              <span className="text-foreground">Close and reopen the dialog to replace the current material.</span>
            </AlertMessage>
          )}
          <fieldset disabled={blocked} className="grid min-w-0 gap-4 text-sm">
            {mode === 'replace' ? (
              <AlertMessage defaultExpanded type="warning">
                <span className="text-foreground">
                  Replacing this login affects every linked resource, including those you can’t see. You can see{' '}
                  {resource?.visibleUses} linked {resource?.visibleUses === 1 ? 'resource' : 'resources'}.
                </span>
              </AlertMessage>
            ) : (
              <>
                {(props.destination || (props.method && !vault)) && (
                  <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                    <Icon aria-hidden className="size-4 shrink-0 text-muted-foreground" />
                    <span className="font-medium">{props.method ? methodLabels[method] : usageLabel(usage)}</span>
                    {props.destination && (
                      <span className="font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">
                        {destination}
                      </span>
                    )}
                  </div>
                )}
                <div className="grid gap-2">
                  <div className="flex items-center gap-1">
                    <Label htmlFor="inline-credential-name">Name</Label>
                    <span aria-hidden="true" className="text-destructive">
                      *
                    </span>
                  </div>
                  <Input
                    id="inline-credential-name"
                    aria-describedby="inline-credential-name-hint"
                    required
                    value={current.name}
                    onChange={(event) => set({ name: event.target.value })}
                    placeholder={
                      usage === 'Sops'
                        ? 'stack-age'
                        : provider
                          ? 'payments-prod'
                          : usage === 'Git'
                            ? 'git-reader'
                            : 'image-pull'
                    }
                  />
                  <p id="inline-credential-name-hint" className="text-xs leading-5 text-muted-foreground">
                    {nameHint}
                  </p>
                </div>
                {!props.method && (
                  <div className="grid gap-2">
                    <Label htmlFor="inline-credential-method">Method</Label>
                    {methodSelect(set)}
                  </div>
                )}
                {!props.destination && method !== Method.SopsAge ? (
                  <div className="grid gap-2">
                    <Label htmlFor="inline-credential-destination">Destination</Label>
                    {destinationInput(set)}
                  </div>
                ) : (
                  http && <HttpConfirmation checked={current.confirmed} onChange={(confirmed) => set({ confirmed })} />
                )}
              </>
            )}
            {mode === 'replace' && vault && (
              <>
                <Label>Base URL</Label>
                {destinationInput(set)}
                {redirect && (
                  <Label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={current.redirect}
                      onChange={(e) => set({ redirect: e.target.checked })}
                    />
                    Redirect secrets for {resource.visibleUses} visible{' '}
                    {resource.visibleUses === 1 ? 'resource' : 'resources'}. Other consumers may be affected.
                  </Label>
                )}
              </>
            )}
            {mode === 'replace' && !vault && http && (
              <HttpConfirmation checked={current.confirmed} onChange={(confirmed) => set({ confirmed })} />
            )}
            {!disabled && loginFields(set)}
            {props.inline && (
              <div className="border-t border-border/60 pt-2">
                <details
                  className="group scroll-mb-(--surface-padding)"
                  onToggle={({ currentTarget }) => {
                    if (currentTarget.open) currentTarget.scrollIntoView({ block: 'nearest' });
                  }}>
                  <summary className="flex cursor-pointer list-none items-center gap-2 rounded-md py-2 font-medium hover:text-primary focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
                    <Tags aria-hidden className="size-4 text-muted-foreground" />
                    <span>Description and tags</span>
                    <span className="ml-auto text-xs font-normal text-muted-foreground">Optional</span>
                    <ChevronDown
                      aria-hidden
                      className="size-4 text-muted-foreground transition-transform group-open:rotate-180 motion-reduce:transition-none"
                    />
                  </summary>
                  <div className="grid gap-3 pt-1">
                    <MarkdownDescriptionEditor
                      aria-label="Description"
                      aria-invalid={!!descriptionError}
                      value={current.description}
                      placeholder="Describe how this credential is used"
                      onChange={(event) => set({ description: event.target.value })}
                    />
                    <ResourceTagSelector
                      showAddLabel
                      value={current.tagIds}
                      disabled={blocked}
                      onChange={(tagIds) => set({ tagIds })}
                    />
                  </div>
                </details>
                {descriptionError && (
                  <p role="alert" className="mt-2 text-xs text-destructive">
                    Description is too long. {descriptionError}
                  </p>
                )}
              </div>
            )}
          </fieldset>
        </DialogBody>
        <DialogFooter className={props.inline ? 'flex-row flex-wrap justify-end' : undefined}>
          {props.inline && !disabled && testButton}
          {onClose && (
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
          )}
          {!disabled && (
            <Button type="submit" disabled={submitDisabled}>
              {pending && <LoaderCircle aria-hidden className="size-4 animate-spin" />}
              {mode === 'replace' ? 'Replace credential material' : 'Create credential'}
            </Button>
          )}
        </DialogFooter>
      </form>
    );
  }

  const items: SectionItemConfig<FormValues>[] = [];
  if (mode === 'add') {
    const destinationField = defineField<FormValues, 'destination'>({
      key: 'destination',
      label: 'Destination',
      required: true,
      description: infisical
        ? 'Use an HTTPS base URL including any proxy prefix.'
        : doppler
          ? 'Doppler uses a fixed endpoint. Enter the project and config for this token.'
          : vault
            ? 'Enter the base URL, including any reverse proxy prefix.'
            : fixedHost(method)
              ? 'This registry has a fixed host.'
              : usage === 'Registry'
                ? 'Enter the registry host and optional port. Set the image namespace on the registry.'
                : 'Include the scheme, host and optional port. Leave out the repository path.',
      validate: (value) => (value.trim() ? null : 'Enter a destination.'),
      render: (_, set) => destinationInput(set),
    });
    items.push(
      defineGroupField<FormValues>({
        id: 'details',
        navigation: { icon: ClipboardList },
        label: 'Credential details',
        items: [
          defineField({
            key: 'name',
            label: 'Name',
            required: true,
            inlineDescription: true,
            description: nameHint,
            validate: (value) => (validName(value) ? null : 'Enter a valid credential name.'),
            render: (value, set) => (
              <FieldInput value={value} placeholder="release-bot" onChange={(name) => set({ name })} />
            ),
          }),
          defineField({
            key: 'description',
            label: 'Description',
            validate: validateCredentialDescription,
            render: (value, set) => (
              <FieldTextArea
                markdown
                value={value}
                placeholder="What is this credential used for?"
                onChange={(description) => set({ description })}
              />
            ),
          }),
          defineField({
            key: 'tagIds',
            label: 'Tags',
            render: (value, set) => (
              <ResourceTagSelector showAddLabel value={value} onChange={(tagIds) => set({ tagIds })} />
            ),
          }),
        ],
      }),
      defineGroupField<FormValues>({
        id: 'access',
        navigation: { icon: Shield },
        label: sops ? 'Access' : 'Destination and access',
        items: [
          defineRowField({
            id: 'scope',
            className: 'max-w-lg',
            fields: [
              defineField({
                key: 'usage',
                label: 'Resource type',
                required: true,
                render: (value, set) => (
                  <DescribedSelect<Usage>
                    aria-label="Resource type"
                    className="w-full"
                    value={value}
                    options={usageOptions}
                    onValueChange={(next) => {
                      if (next === usage) return;
                      const method = methods[next][0];
                      set({
                        usage: next,
                        method,
                        destination: fixedHost(method) ?? '',
                        project: '',
                        environment: '',
                        config: '',
                        mountPath: 'secret',
                        confirmed: false,
                        loginReady: false,
                      });
                    }}
                  />
                ),
              }),
              defineField({
                key: 'method',
                label: 'Method',
                required: true,
                render: (_, set) => methodSelect(set),
              }),
            ],
          }),
          ...(sops ? [] : [destinationField]),
          ...(vault
            ? [
                defineField<FormValues>({
                  key: 'mountPath',
                  label: 'Mount path',
                  inlineDescription: true,
                  description: 'KV v2 mount only. Leave out /v1 and /data.',
                  render: (value, set) => (
                    <FieldInput
                      value={value}
                      placeholder="secret"
                      onChange={(mountPath) => set({ mountPath, redirect: false })}
                    />
                  ),
                }),
              ]
            : []),
        ],
      }),
      defineField({
        key: 'loginReady',
        id: 'login',
        navigation: { icon: LogIn },
        label: sops ? 'Age key' : 'Login',
        required: true,
        persistDraft: false,
        description: !sops
          ? 'Citadel encrypts the login. You can replace it later, but you can’t view it again.'
          : tool?.ready
            ? 'Citadel encrypts the key. Select and test it where you use encrypted files.'
            : undefined,
        render: (_, set) => {
          if (disabled) return null;
          if (sops && !tool?.ready) return <p role="status">{sopsHint}</p>;
          return loginFields(set);
        },
      }),
    );
  } else {
    items.push(
      defineField({
        id: 'authentication',
        navigation: { icon: CitadelIcons.Credential },
        key: 'method',
        label: 'Authentication',
        render: () => (
          <Authentication
            resource={resource}
            actions={
              <div className="flex flex-wrap gap-2">
                {provider && resource.canUse && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={testing || stale}
                    onClick={() => void testConnection()}>
                    Test connection
                  </Button>
                )}
                {resource.canReplace && !disabled && <ReplaceCredential resource={resource} />}
              </div>
            }
          />
        ),
      }),
      defineField({
        id: 'linked-resources',
        navigation: { icon: Link2 },
        key: 'visibleUses',
        label: 'Linked resources',
        labelSuffix: <Badge variant="secondary">{resource.visibleUses} visible</Badge>,
        ignoreFormDisabled: true,
        render: () => <LinkedResources resource={resource} />,
      }),
    );
  }
  const schema = { '': defineSection<FormValues>({ title: '', items }) };
  return (
    <FormShell<FormValues>
      mode={mode}
      schema={schema}
      original={original}
      update={update}
      setUpdate={setUpdate}
      draftKey={mode === 'add' ? 'credential:new' : undefined}
      draftVersion="new"
      prepareDraft={credentialDraft}
      onReset={() => {
        if (usernameRef.current) usernameRef.current.value = '';
        if (secretRef.current) secretRef.current.value = '';
        setUpdate({});
      }}
      onSave={mode === 'add' ? () => save(current) : null}
      disabled={disabled || stale}
      pending={pending}
      saveDisabled={!canSubmit}
    />
  );
}
