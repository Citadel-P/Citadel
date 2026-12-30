import { useState } from 'react';
import { ArrowUpRight, LockKeyhole, X } from 'lucide-react';
import { Link } from 'react-router';
import type { StackSpec } from '@/api/generated/api.types';
import { FieldInput, type FieldChange } from '@/components/custom/form-builder';
import { FormFieldAccessibilityContext } from '@/components/custom/form-field-accessibility';
import { AlertMessage } from '@/components/custom/alert-message';
import { StateBadge } from '@/components/custom/state-badge';
import { Button } from '@/components/ui/button';
import { CredentialPicker } from '@/features/credentials/picker';
import { SopsInstallControl } from '@/features/instance/tools';
import type { StackInput } from './form';
import { pendingSops, type useSopsReview } from './hooks/useSopsReview';

function MissingInput({ path, apply }: { path: string; apply: (source: string, path: string) => void }) {
  const [input, setInput] = useState<string>();
  if (input === undefined)
    return (
      <Button size="sm" type="button" variant="outline" onClick={() => setInput('')}>
        Supply {path} with SOPS
      </Button>
    );
  const source = input.trim().replace(/^(\.\/)+/, '');
  return (
    <div className="flex flex-wrap items-center gap-2">
      <FieldInput
        className="max-w-xs font-mono"
        aria-label={'Encrypted source for ' + path}
        value={input}
        placeholder="api.enc.env"
        onChange={setInput}
      />
      <Button
        size="sm"
        type="button"
        variant="outline"
        disabled={!source || source === path}
        onClick={() => apply(source, path)}>
        Use as {path}
      </Button>
      <Button
        size="icon-sm"
        type="button"
        variant="ghost"
        aria-label="Cancel mapping"
        onClick={() => setInput(undefined)}>
        <X />
      </Button>
    </div>
  );
}

type Panel = ReturnType<typeof useSopsReview>['panel'];

function VerificationStatus({ model }: { model: Panel }) {
  const { credential, tool, testing, pending, verified, material, needsReview } = model.verification;
  if (!model.permitted) return 'Restricted';
  if (testing || pending) return 'Testing…';
  if (model.verification.error) return 'Test failed';
  if (verified) {
    const revision = model.source === 'Git' ? model.commit : verified.revision.replace(/^sha256:/, '');
    const { keys } = verified;
    return (
      <StateBadge
        value="Valid"
        title={revision ?? undefined}
        label={`Verified · ${keys} ${keys === 1 ? 'key' : 'keys'}`}
      />
    );
  }
  if (needsReview) return 'Review required';
  if (!credential) return null;
  return tool?.ready && material && model.connected ? 'Connected' : 'Unverified';
}

function SopsSetup({ model, include }: { model: Panel; include: (credential?: string) => void }) {
  const {
    mode,
    permitted,
    moving,
    editingHost,
    stackId,
    previouslyProtected,
    locked,
    verification,
    pendingFiles,
    bindLater,
    inFiles,
  } = model;
  const { ready, target, generation } = model.review;
  const { credential, pending, setup, tool, revisionChanged, canTest, check, verified, material } = verification;
  if (bindLater && !pendingFiles) {
    if (!permitted) return null;
    return (
      <AlertMessage
        type="info"
        title={
          model.review.selected.length === 1
            ? 'Encrypted environment file detected'
            : 'Encrypted environment files detected'
        }
        defaultExpanded
        className="my-0">
        {stackId && !model.unbound ? (
          <Link to="#bindings" className="table-link inline-flex items-center gap-1">
            Configure binding
            <ArrowUpRight className="size-3.5" />
          </Link>
        ) : previouslyProtected ? (
          'Saving changes requires a new SOPS binding before deployment.'
        ) : stackId ? (
          'Connect an age credential in Bindings after saving.'
        ) : (
          'Connect an age credential in Bindings after creating the Stack.'
        )}
      </AlertMessage>
    );
  }
  const summary = mode === 'test';
  const picker = !bindLater && permitted && target && tool?.ready && (
    <CredentialPicker
      key={generation + '/' + credential}
      usage="Sops"
      target={target}
      summary={summary}
      disabled={locked}
      value={credential ? { kind: 'Credential', credentialId: credential } : undefined}
      onRevisionChange={revisionChanged}
      onChange={(v) => {
        if (v.kind !== 'Credential' || locked) return;
        if (verification.select(v.credentialId)) include(v.credentialId);
      }}
    />
  );
  const hasPicker = !!picker && !moving && !editingHost && !!credential;
  return (
    <div className="flex flex-wrap items-center gap-2">
      <span className="inline-flex items-center gap-1.5 font-medium">
        <LockKeyhole className="size-4" /> SOPS
      </span>
      {permitted &&
        !bindLater &&
        (moving ? (
          <span>
            {setup
              ? 'Remove unsaved encrypted files before changing the platform.'
              : 'Save the platform change before setting up SOPS.'}
          </span>
        ) : !target ? (
          <span>Choose a platform and load the source to connect a credential.</span>
        ) : editingHost ? (
          <span>Save or reset host edits before testing the files on disk.</span>
        ) : picker ? (
          <div className={summary ? 'min-w-0 truncate' : 'min-w-32 max-w-60 flex-1'}>{picker}</div>
        ) : verification.loading ? (
          <span role="status">Checking SOPS…</span>
        ) : (
          <SopsInstallControl key={generation} disabled={locked}>
            {tool?.canManage ? 'Set up SOPS' : 'Check SOPS availability'}
          </SopsInstallControl>
        ))}
      {!bindLater && (
        <span role="status" className="empty:hidden text-xs text-muted-foreground">
          <VerificationStatus model={model} />
        </span>
      )}
      {permitted && inFiles && (bindLater ? pendingFiles : hasPicker && setup) && (
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={locked || (bindLater ? !ready : !material)}
          onClick={() => include()}>
          Include new files
        </Button>
      )}
      {hasPicker && !setup && (!inFiles || !verified) && (
        <Button type="button" size="sm" variant="outline" disabled={locked || !canTest || pending} onClick={check}>
          Test access
        </Button>
      )}
    </div>
  );
}

export function SopsPanel({ model, set }: { model: Panel; set: FieldChange<StackInput> }) {
  const { selected, missing, error, entries, newFiles, unused, hooks, retry } = model.review;
  if (!selected.length && !missing.length && !error) return null;
  const { source, permitted, reselect, canMap, commit, locked, verification, bindLater, inFiles } = model;
  const { credential, needsReview } = verification;
  const git = source === 'Git';
  const showSetup = !bindLater || !credential || model.unbound || model.pendingFiles;
  const change = (files: typeof selected, id = credential) => {
    set((previous) => ({
      spec: {
        ...previous.spec,
        $type: source,
        sops: files.length ? pendingSops(files, bindLater ? null : id) : null,
      } as StackSpec,
    }));
  };
  const mapFile = (path: string, useAs?: string) => {
    const remaining = selected.filter((item) => item.path !== path);
    if (source === 'Host' && (useAs || selected.some((item) => item.path === path && item.useAs))) reselect?.();
    change(useAs ? [...remaining, { path, useAs }] : remaining);
  };
  return (
    <FormFieldAccessibilityContext.Provider value={undefined}>
      <div className={inFiles ? 'grid min-w-0 gap-2 text-sm empty:hidden' : 'grid min-w-0 gap-3 text-sm'}>
        {!!selected.length && showSetup && <SopsSetup model={model} include={(id) => change(selected, id)} />}
        {!!selected.length && (
          <>
            {permitted &&
              entries.map(({ path, useAs, usage, removable }) => {
                const showUsage = showSetup && (git || selected.length > 1 || needsReview || usage?.services.length);
                if (inFiles && !removable && !showUsage) return null;
                return (
                  <div key={path} className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs">
                    <code className="break-all">
                      {path}
                      {useAs && ' → ' + useAs}
                    </code>
                    {showSetup && usage && (
                      <span className="text-muted-foreground">
                        {[usage.project && 'Project interpolation', usage.services.join(', ')]
                          .filter(Boolean)
                          .join(' · ')}
                      </span>
                    )}
                    {inFiles && removable && (
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        disabled={locked || (!!useAs && !canMap)}
                        onClick={() => mapFile(path)}>
                        {useAs ? 'Remove mapping' : 'Remove file'}
                      </Button>
                    )}
                  </div>
                );
              })}
            {!inFiles && newFiles && (
              <Link className="table-link" to="#config">
                Review new files in Config
              </Link>
            )}
            {needsReview && !bindLater && (
              <p role="status">Review the file destinations, test access and save to approve the changes.</p>
            )}
            {git && !commit && <p role="status">Synchronize the Git branch before testing its files.</p>}
            {!!unused.length && (
              <p role="alert" className="text-destructive">
                Enable Compose interpolation or reference {unused.join(', ')} in a service’s env_file.
              </p>
            )}
            {hooks && (
              <p role="alert" className="text-destructive">
                Remove Pre Deploy and Post Deploy commands to use SOPS.
              </p>
            )}
          </>
        )}
        {inFiles && !locked && canMap && !!missing.length && (
          <div className="flex flex-wrap gap-2">
            {missing.map((path) => (
              <MissingInput key={path} path={path} apply={mapFile} />
            ))}
          </div>
        )}
        {(verification.error || error) && (
          <div className="flex items-center gap-2">
            <p role="alert" className="text-destructive">
              {verification.error || error}
            </p>
            <Button type="button" size="sm" variant="outline" disabled={locked} onClick={retry}>
              Recheck files
            </Button>
          </div>
        )}
      </div>
    </FormFieldAccessibilityContext.Provider>
  );
}
