import { type ReactNode, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import {
  ResourceBindingKind,
  type ResourceBindingScope,
  type BindingInput,
  type BindingSourceInput,
  type ResourceBindingView,
  type SecretDefinitionView,
} from '@/api/generated/api.types';
import type { ResourceResponse } from '@/api/types';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogDescription,
  DialogHeader,
  DialogFooter,
} from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Checkbox } from '@/components/ui/checkbox';
import { ResourceSelectorField } from '@/components/custom/common';
import { ChevronDown, Plus, Variable } from 'lucide-react';
import { bindingSourceIcon, CitadelIcons } from '@/lib/icons';
import { methodIcons, methodLabels, methods } from '@/features/credentials/methods';
import { CredentialForm } from '@/features/credentials/form/form';
import { credentialKeys } from '@/features/credentials/queries';
import { useCredentialsGroup } from '@/features/credentials/useCredentialsGroup';
import { invalidateBindingQueries } from './actions';
import {
  emptyReference,
  isReferenceComplete,
  EXTERNAL_SECRET_INPUT,
  savedSecretOptions,
  type ExternalDraft,
  toExternalSecretInput,
  toExternalSecretTestInput,
} from '@/lib/resource-binding-input';
import { ExternalSecretFields, useExternalSecretTest } from './secret-fields';

export type Draft = { selected?: string; kind: ResourceBindingKind; entry?: ResourceBindingView };
export function AddBinding({
  disabled,
  primary,
  onAdd,
  children,
}: {
  disabled?: boolean;
  primary?: boolean;
  onAdd: (draft: Draft) => void;
  children?: ReactNode;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button type="button" disabled={disabled} size="sm" variant={primary ? 'default' : 'outline'}>
          {primary && <Plus className="size-3.5" />}
          Add Binding
          <ChevronDown />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuItem onSelect={() => onAdd({ kind: ResourceBindingKind.Variable })}>
          <Variable />
          Variable
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => onAdd({ kind: ResourceBindingKind.Secret })}>
          <CitadelIcons.Secret />
          Secret
        </DropdownMenuItem>
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

const bindingNamePattern = /^[_a-z][_a-z0-9]{0,127}$/i;

type EditorProps = {
  target?: { scope: ResourceBindingScope; resourceId: string };
  draft: Draft;
  entries: ResourceBindingView[];
  secrets: SecretDefinitionView[];
  global?: boolean;
  canChoose: boolean;
  disabled?: boolean;
  onClose: () => void;
  onSave: (input: BindingInput) => Promise<void>;
};
export function BindingEditor({
  target,
  draft,
  entries,
  secrets,
  global,
  canChoose,
  disabled,
  onClose,
  onSave,
}: EditorProps) {
  const { entry, kind } = draft;
  const override = entry?.isInherited;
  const edit = override ? undefined : entry;
  const variable = kind === ResourceBindingKind.Variable;
  const [enteredName, setEnteredName] = useState(entry?.name);
  const [value, setValue] = useState(edit?.value ?? '');
  const [choice, setChoice] = useState<'local' | 'existing' | ExternalDraft>();
  const [existing, setExisting] = useState(edit?.secretId ?? draft.selected);
  const [creating, setCreating] = useState(false);
  const [saving, setSaving] = useState(false);
  const [confirmed, setConfirmed] = useState('');
  const [hasValue, setHasValue] = useState(false);
  const secret = useRef<HTMLInputElement>(null);
  const client = useQueryClient();
  const { credentials, capabilities, isError } = useCredentialsGroup([], canChoose && !variable);
  const providers =
    canChoose && !isError
      ? (credentials ?? []).filter((c) => methods.SecretProvider.includes(c.method) && c.canUse)
      : [];
  const options = [
    { id: 'local', name: 'Citadel encrypted secret' },
    { id: 'existing', name: 'Existing secret' },
    ...providers.map((c) => ({
      id: c.id,
      icon: methodIcons[c.method],
      name: (c.method === 'VaultKvV2' ? 'Vault / OpenBao' : methodLabels[c.method]) + ' · ' + c.name,
    })),
    ...(canChoose && !isError && capabilities?.canWrite ? [{ id: 'connect', name: '+ Connect secret provider' }] : []),
  ];
  // Definitions and credentials load independently. Only an explicit edit overrides the saved source.
  const original = secrets.find((s) => s.id === edit?.secretId);
  const staleSource = !!(original && edit?.secretRevision && original.revision !== edit.secretRevision);
  const initialReference = useMemo(
    () => (original?.credentialId && !staleSource ? toExternalSecretInput(original) : undefined),
    [original, staleSource],
  );
  const shared = original && (original.global || entries.some((e) => e.id !== edit?.id && e.secretId === original.id));
  const encrypted = original?.providerType === 'InternalEncrypted' && !shared;
  const fallback = (edit?.secretId && !encrypted) || draft.selected ? 'existing' : 'local';
  const initialSource =
    initialReference && providers.some((p) => p.id === initialReference.credentialId) ? initialReference : fallback;
  const active = choice ?? initialSource;
  const external = typeof active !== 'string';
  const reference = external ? active : EXTERNAL_SECRET_INPUT;
  const source = external ? reference.credentialId : active;
  const selected = options.find((o) => o.id === source);
  const saved = secrets.find((s) => s.id === existing);
  // Follow the source only until the user edits the name, including clearing it.
  const suggestedName = external ? reference.externalKey.trim() : source === 'existing' ? (saved?.name ?? '') : '';
  const name = enteredName ?? (bindingNamePattern.test(suggestedName) ? suggestedName : '');
  const key = name.trim().toLowerCase();
  const validName = bindingNamePattern.test(key);
  const same = entries.find((e) => e.name.toLowerCase() === key && e.id !== edit?.id);
  const incoming = same?.isInherited ? same : undefined;
  const current = entries.find((e) => e.id === entry?.id);
  const conflict =
    entry &&
    (!current
      ? 'deleted'
      : staleSource ||
          current.revision !== entry.revision ||
          current.inheritedRevision !== entry.inheritedRevision ||
          current.value !== entry.value
        ? 'changed'
        : null);
  const { isTesting, onTest } = useExternalSecretTest(
    reference,
    target,
    conflict ?? providers.find((p) => p.id === source)?.rowVersion,
  );
  const unmask = edit?.inheritedRevision && key !== edit.name.toLowerCase();
  const confirmation =
    incoming || unmask || (global && edit) ? JSON.stringify([key, incoming?.revision, edit?.revision]) : '';
  const validRef = !!selected && isReferenceComplete(reference);
  const ready = variable || (source === 'local' ? encrypted || hasValue : source === 'existing' ? !!saved : validRef);
  const blocked = disabled || saving || isTesting || !!conflict;
  function select(id: string, method = providers.find((p) => p.id === id)?.method) {
    if (id === 'connect') {
      setCreating(true);
      return;
    }
    if (source === id) return;
    setChoice(
      id === 'local' || id === 'existing'
        ? id
        : initialReference?.credentialId === id
          ? initialReference
          : emptyReference(id, method),
    );
    setExisting(edit?.secretId ?? draft.selected);
    setHasValue(false);
  }
  async function save() {
    let data: BindingSourceInput;
    if (variable) data = { kind: 'Variable', value };
    else if (active === 'existing' && saved) data = { kind: 'Existing', secretId: saved.id };
    else if (active === 'local') {
      const replacement = hasValue && secret.current?.value;
      if (replacement) data = { kind: 'Encrypted', value: replacement };
      else if (encrypted) data = { kind: 'Existing', secretId: original.id };
      else return;
    } else if (external) {
      // An External write creates a new definition. Keep the existing ID for renames and reverted edits.
      const next = toExternalSecretTestInput(reference);
      const unchanged =
        initialReference && JSON.stringify(next) === JSON.stringify(toExternalSecretTestInput(initialReference));
      data =
        original && unchanged ? { kind: 'Existing', secretId: original.id } : { kind: 'External', reference: next };
    } else return;
    setSaving(true);
    try {
      await onSave({
        id: edit?.id,
        name: name.trim(),
        source: data,
        expected: edit?.revision,
        inherited: edit?.inheritedRevision,
        incoming: incoming?.revision,
      });
      onClose();
    } catch {
      void invalidateBindingQueries(client, !variable);
      toast.error('Could not save this binding. Review the current sources and try again.');
    } finally {
      setSaving(false);
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[90dvh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.Binding}>
            {override ? 'Override' : edit ? 'Edit' : 'Add'} {variable ? 'variable' : 'secret'}
          </DialogTitle>
          <DialogDescription>
            {global
              ? edit && !variable
                ? 'Changing the source affects only this binding and workloads that inherit it. Other bindings keep their saved secret.'
                : 'Global bindings are inherited unless a workload overrides them.'
              : override
                ? 'This local binding will replace the inherited ' + entry?.kind.toLowerCase() + ' for this workload.'
                : `Available only to this ${target?.scope === 'SwarmService' ? 'Swarm Service' : (target?.scope ?? 'workload')}. Resolved at deployment time.`}
          </DialogDescription>
        </DialogHeader>
        {conflict && (
          <p role="alert" className="text-sm text-destructive">
            This binding was {conflict}. Reopen it to review the current source.
          </p>
        )}
        <fieldset disabled={blocked} className="grid min-w-0 gap-4">
          {!variable && (
            <>
              <div className="grid gap-2">
                <Label>Source</Label>
                <ResourceSelectorField
                  aria-label="Source"
                  matchTriggerWidth
                  items={options}
                  getIcon={(item) => ('icon' in item ? item.icon : undefined)}
                  selected={selected}
                  allowClear={false}
                  placeholder="Choose source"
                  onSelect={(item) => item && select(item.id)}
                />
              </div>
              {source === 'existing' && (
                <div className="grid gap-2">
                  <Label>Saved secret</Label>
                  <ResourceSelectorField
                    aria-label="Saved secret"
                    matchTriggerWidth
                    items={savedSecretOptions(secrets)}
                    getIcon={(item) => bindingSourceIcon(item.source)}
                    selected={saved?.id}
                    placeholder="Choose a secret"
                    allowClear={false}
                    onSelect={(s) => {
                      setChoice('existing');
                      setExisting(s?.id);
                    }}
                  />
                </div>
              )}
              {external && (
                <>
                  {shared && !choice && (
                    <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
                      This reference is shared.
                      <Button type="button" size="sm" variant="outline" onClick={() => setChoice(reference)}>
                        Change for this binding
                      </Button>
                    </div>
                  )}
                  <fieldset disabled={shared && !choice} className="min-w-0">
                    <ExternalSecretFields
                      inline
                      input={reference}
                      providers={providers}
                      onInputChange={(change) => setChoice(typeof change === 'function' ? change(reference) : change)}
                    />
                  </fieldset>
                </>
              )}
            </>
          )}
          <Label className="grid gap-2">
            {variable ? 'Name' : 'Binding name'}
            <Input
              placeholder="DATABASE_URL"
              maxLength={128}
              value={name}
              readOnly={override}
              onChange={(e) => setEnteredName(e.target.value)}
            />
          </Label>
          {key && !validName && (
            <p role="alert" className="text-sm text-destructive">
              Use letters, digits and underscores. Start with a letter or underscore.
            </p>
          )}
          {same && !incoming && (
            <p role="alert" className="text-sm text-destructive">
              This name is already in use.
            </p>
          )}
          {variable ? (
            <Label className="grid gap-2">
              Value
              <Input placeholder="Value" value={value} onChange={(e) => setValue(e.target.value)} />
            </Label>
          ) : source === 'local' ? (
            <Label className="grid gap-2">
              Secret value
              <Input
                type="password"
                autoComplete="new-password"
                placeholder={encrypted ? 'Saved secret — enter a replacement' : undefined}
                ref={secret}
                onChange={(e) => setHasValue(!!e.target.value)}
              />
            </Label>
          ) : null}
          {confirmation && (
            <Label className="flex items-center gap-2">
              <Checkbox
                checked={confirmation === confirmed}
                onCheckedChange={(v) => setConfirmed(v === true ? confirmation : '')}
              />
              {unmask ? 'Restore the inherited value for the previous name. ' : ''}
              {incoming
                ? 'Override the inherited ' +
                  incoming.kind.toLowerCase() +
                  ' ' +
                  incoming.name +
                  '.' +
                  (kind !== incoming.kind ? ' The type will change. Review linked files before deploying.' : '')
                : global
                  ? 'Apply this change to all inheriting workloads.'
                  : ''}
            </Label>
          )}
        </fieldset>
        <DialogFooter>
          {external && (
            <Button type="button" variant="outline" disabled={!validRef || blocked} onClick={onTest}>
              Test access
            </Button>
          )}
          <Button type="button" variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="button"
            disabled={
              blocked || !validName || !ready || (!!same && !incoming) || (!!confirmation && confirmation !== confirmed)
            }
            onClick={save}>
            {variable || edit ? 'Save' : 'Add secret'}
          </Button>
        </DialogFooter>
        <Dialog open={creating} onOpenChange={setCreating}>
          <DialogContent scrollBody>
            <DialogHeader>
              <DialogTitle icon={CitadelIcons.Secret}>Connect secret provider</DialogTitle>
              <DialogDescription>You can reuse this credential even if you cancel the binding.</DialogDescription>
            </DialogHeader>
            <CredentialForm
              inline
              mode="add"
              usage="SecretProvider"

              onClose={() => setCreating(false)}
              onCreated={(c) => {
                setCreating(false);
                const list = client.getQueryData<ResourceResponse<'listCredentials'>>(credentialKeys.list());
                if (
                  list?.data.credentials.some(
                    (v) => v.id === c.id && v.canUse && methods.SecretProvider.includes(v.method),
                  )
                )
                  select(c.id, c.method);
                else toast.info('Credential saved. Check Use permission before attaching it.');
              }}
            />
          </DialogContent>
        </Dialog>
      </DialogContent>
    </Dialog>
  );
}
