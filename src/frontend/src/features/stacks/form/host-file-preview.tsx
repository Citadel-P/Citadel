import { useEffectEvent, useLayoutEffect, useMemo, useState } from 'react';
import { Eye, EyeOff, FileCode2, FileText, LockKeyhole } from 'lucide-react';
import type { editor as Monaco } from 'monaco-editor';
import type { HostFilePreviewView, HostProjectFileView, HostSelection } from '@/api/generated/api.types';
import { useMutate } from '@/lib/hooks';
import {
  canShowCachedResource,
  notifyRequestError,
  requestErrorMessage,
  requestErrorStatus,
} from '@/lib/request-error';
import { Button } from '@/components/ui/button';
import { StateBadge } from '@/components/custom/state-badge';
import {
  languageFor,
  FileEditorPane,
  FileEditorToolbar,
  WorkloadFileTabs,
} from '@/components/custom/workload-file-editor';
import { Badge } from '@/components/ui/badge';
import { composeVariables } from '@/lib/compose-files';
import { bindingEditorClass } from '@/lib/file-bindings';
import { MonacoEditor } from '@/lib/monaco';

const labels: Record<string, string> = {
  compose: 'Compose file',
  project: 'Project environment',
  env_file: 'Service environment',
  label_file: 'Service labels',
  configs: 'Configuration',
  secrets: 'Secret',
};

type PreviewFile = HostProjectFileView & { label: string };

function description(file: PreviewFile) {
  return file.label + (file.optional ? ' · Optional' : '');
}

export function HostComposePane({
  text,
  expanded,
  files,
  readOnly,
  onChange,
}: {
  text: string;
  expanded: boolean;
  files?: HostProjectFileView[];
  readOnly: boolean;
  onChange?: (text: string) => void;
}) {
  const [editor, setEditor] = useState<Monaco.IStandaloneCodeEditor>();
  const references = useMemo(() => {
    const project = files
      ?.filter((file) => file.role === 'project' && file.present)
      .map((file) => ({ path: file.path, project: true }));
    const { sources } = composeVariables(text, project ?? [], []);
    // The linked editor receives just this document. It cannot resolve the
    // project's private environment or approved binding consumers.
    return files
      ? sources
      : sources.map((row) => ({
          ...row,
          source: 'Checked on deploy',
          status: 'deferred' as const,
        }));
  }, [text, files]);
  return (
    <FileEditorPane
      expanded={expanded}
      editor={editor}
      references={{
        rows: references,
        missingHint: 'Check the project environment and review Stack bindings before deploying.',
      }}>
      <MonacoEditor
        language="yaml"
        readOnly={readOnly}
        value={text}
        onEditor={setEditor}
        onValueChange={onChange}
        minHeight={340}
        fillHeight={expanded}
        className={bindingEditorClass}
      />
    </FileEditorPane>
  );
}

type InputSource = { platformId: string; onDenied: (error: unknown) => void } & (
  { stackId: string } | { selection: HostSelection; incomplete?: boolean }
);

export function projectTabs(files: HostProjectFileView[]) {
  // The default .env may also be required by a service. Show each path
  // once and make it optional only if every reference is optional.
  const paths = new Map<string, PreviewFile>();
  for (const file of files) {
    if (file.role === 'bind' && file.present) continue;
    const prior = paths.get(file.path);
    const label = labels[file.role] ?? 'File';
    if (prior) {
      prior.optional &&= file.optional;
      prior.present &&= file.present;
      if (prior.role !== file.role) prior.label += ' · ' + label;
      // A secret reference always wins. Never auto-open an environment file as a config.
      if (file.role === 'secrets' || prior.role === 'configs' || (prior.role === 'project' && file.role === 'env_file'))
        prior.role = file.role;
    } else paths.set(file.path, { ...file, label });
  }
  const rows = [...paths.values()];
  return { tabs: rows.filter((file) => file.present), absent: rows.filter((file) => !file.present) };
}

export function HostProjectFiles({ files, source }: { files: HostProjectFileView[]; source: InputSource }) {
  const { tabs, absent } = useMemo(() => projectTabs(files), [files]);
  return (
    <>
      {tabs.length > 0 && <HostFileTabs tabs={tabs} source={source} />}
      {absent.map((file) => (
        <div key={file.path} className="flex flex-wrap items-center gap-2 text-xs">
          <code className="break-all">{file.path}</code>
          <StateBadge
            value={
              file.optional
                ? 'Optional · absent'
                : ['bind', 'configs', 'secrets'].includes(file.role)
                  ? 'Unavailable'
                  : 'Missing'
            }
            tone={file.optional ? 'unknown' : 'danger'}
          />
        </div>
      ))}
      {absent.some((file) => !file.optional) && (
        <p role="alert">Check the required files, mount paths and access on the host, then load again.</p>
      )}
    </>
  );
}

export function inputTab(file: PreviewFile) {
  return {
    name: file.path,
    icon: file.role === 'compose' ? FileCode2 : file.role === 'configs' ? FileText : LockKeyhole,
    hint: description(file),
  };
}

function protectedReason(file: PreviewFile, source: InputSource) {
  if (file.path.startsWith('/') || !['configs', 'project', 'env_file', 'label_file'].includes(file.role))
    return 'Citadel checks this read-only mount without reading its contents.';
  if ('stackId' in source) return;
  if (source.incomplete) return 'Complete the project selection and load the Compose file again to open this file.';
  if (file.role === 'project') {
    const name = file.path.split('/').pop()!;
    if (!name.endsWith('.env') && !name.startsWith('.env.'))
      return 'This custom environment filename can be opened after linking the Stack.';
  }
}

export function HostInputPane({ file, source }: { file: PreviewFile; source: InputSource }) {
  const request = useMutate('openHostStackInput', { meta: { suppressErrorToast: true } });
  const config = file.role === 'configs';
  const reason = protectedReason(file, source);
  const [show, setShow] = useState(config && !reason);
  const [expanded, setExpanded] = useState(false);
  const [text, setText] = useState<string>();
  const [failure, setFailure] = useState<string>();
  const read = useEffectEvent((signal: AbortSignal) =>
    request.savePrivate({
      platformId: source.platformId,
      data: {
        path: file.path,
        role: file.role,
        ...('stackId' in source ? { stackId: source.stackId } : { selection: { ...source.selection, $type: 'Host' } }),
      },
      params: { signal },
    }),
  );
  const denied = useEffectEvent(source.onDenied);
  // Mounted for the selected tab only. Keep the response out of FormBuilder and React Query.
  useLayoutEffect(() => {
    if (!show) return;
    const controller = new AbortController();
    const { signal } = controller;
    void read(signal).then(
      ({ data }) => {
        if (!signal.aborted) setText(data.contents);
      },
      (error: unknown) => {
        if (signal.aborted) return;
        if (!canShowCachedResource(error) || requestErrorStatus(error) === 409) {
          denied(error);
          notifyRequestError(error);
        } else setFailure(requestErrorMessage(error));
      },
    );
    return () => controller.abort();
  }, [show]);
  return (
    <>
      <FileEditorToolbar
        expanded={expanded}
        toggle={text != null ? () => setExpanded(!expanded) : undefined}
        actions={
          !reason &&
          !config && (
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => {
                setText(undefined);
                setExpanded(false);
                setFailure(undefined);
                setShow(!show);
              }}>
              {show ? (
                <>
                  <EyeOff />
                  Hide
                </>
              ) : (
                <>
                  <Eye />
                  Reveal
                </>
              )}
            </Button>
          )
        }>
        <span className="font-medium">{description(file)}</span>
        <Badge variant="secondary" className="font-normal">
          {show ? (
            'Read-only'
          ) : (
            <>
              <LockKeyhole /> Protected
            </>
          )}
        </Badge>
      </FileEditorToolbar>
      {text != null ? (
        <FileEditorPane expanded={expanded}>
          <MonacoEditor
            language={config ? languageFor(file.path) : 'key_value'}
            readOnly
            value={text}
            minHeight={340}
            fillHeight={expanded}
          />
        </FileEditorPane>
      ) : (
        <div className="border-t bg-muted/20 p-5 text-sm text-muted-foreground">
          <code className="break-all">{file.path}</code>
          {failure ? (
            <p role="alert">{failure}</p>
          ) : (
            <p>{reason ?? (show ? 'Loading…' : 'This file stays private until you reveal it.')}</p>
          )}
        </div>
      )}
    </>
  );
}

function HostFileTabs({ tabs, source }: { tabs: PreviewFile[]; source: InputSource }) {
  const [selected, select] = useState<PreviewFile>();
  const [expanded, setExpanded] = useState(false);
  const file = selected && tabs.includes(selected) ? selected : tabs.find((item) => item.role === 'compose');
  return (
    <div className="min-w-0 overflow-hidden rounded-md border">
      <WorkloadFileTabs
        onSelect={(index) => select(tabs[index])}
        tabs={tabs.map((item) => ({ ...inputTab(item), selected: file === item }))}
      />
      {file?.role === 'compose' ? (
        <>
          <FileEditorToolbar
            expanded={expanded}
            toggle={file.content != null ? () => setExpanded(!expanded) : undefined}>
            <span className="font-medium">{description(file)}</span>
            <Badge variant="secondary" className="font-normal">
              Read-only
            </Badge>
          </FileEditorToolbar>
          {file.content != null ? (
            <HostComposePane key={file.path} text={file.content} files={tabs} expanded={expanded} readOnly />
          ) : (
            <p className="p-3 text-sm text-muted-foreground">Load all selected Compose files to preview the YAML.</p>
          )}
        </>
      ) : (
        file && <HostInputPane key={file.path} file={file} source={source} />
      )}
    </div>
  );
}

export function HostFilePreview({
  preview,
  platformId,
  onDenied,
}: {
  preview: HostFilePreviewView;
  platformId: string;
  onDenied: InputSource['onDenied'];
}) {
  const missing = preview.files.some((file) => !file.present && !file.optional);
  return (
    <section aria-label="Compose project preview" className="min-w-0 space-y-3 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <strong className="break-all">{preview.needsName ? 'Compose project' : preview.selection.projectName}</strong>
        {preview.services.length > 0 && (
          <span className="text-muted-foreground">
            {preview.services.length} {preview.services.length === 1 ? 'service' : 'services'}
          </span>
        )}
        {preview.services.map((service) => (
          <code key={service} className="break-all rounded border px-2 py-0.5 text-xs">
            {service}
          </code>
        ))}
      </div>
      <HostProjectFiles
        files={preview.files}
        source={{ platformId, selection: preview.selection, onDenied, incomplete: missing || preview.needsName }}
      />
      {preview.needsName && (
        <p role="alert">Set the Compose project name in Advanced → Compose Settings, then load again.</p>
      )}
      {!missing && !preview.canRender && (
        <p className="text-muted-foreground">
          Files only. A supported Docker Compose plugin is required to import or deploy.
        </p>
      )}
    </section>
  );
}
