import { type ReactNode, useMemo, useState } from 'react';
import { FileCode2, Settings } from 'lucide-react';
import { MonacoDiff, MonacoEditor } from '@/lib/monaco';
import { serializeData } from '@/lib/serialize-data';
import { WorkloadFileTabs } from './workload-file-editor';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { TabActions, TabActionsScope, TabActionsSlot } from './tab-actions';

export function ActivityConfigurationView({
  title,
  children,
  comparing,
  changesTitle = 'Changes since previous deployment',
  onChange,
}: {
  title: string;
  children: ReactNode;
  comparing: boolean;
  changesTitle?: string;
  onChange?: (comparing: boolean) => void;
}) {
  if (!onChange) return children;
  const heading = comparing ? changesTitle : title;
  return (
    <TabActionsScope>
      <div role="group" aria-label={heading} className="flex min-w-0 flex-col gap-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-sm font-medium text-foreground">{heading}</span>
          <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
            <SegmentedControl
              aria-label="Configuration view"
              value={comparing ? 'changes' : 'snapshot'}
              options={[
                { value: 'snapshot', label: 'Snapshot' },
                { value: 'changes', label: 'Changes' },
              ]}
              onValueChange={(value) => onChange(value === 'changes')}
            />
            <TabActionsSlot className="flex items-center border-l pl-2" />
          </div>
        </div>
        {children}
      </div>
    </TabActionsScope>
  );
}

const groups = {
  workload: {
    Environment: ['environment', 'environmentVariables', 'environmentImport', 'sops'],
    Storage: ['volumes', 'mounts'],
    Networking: ['ports', 'networks', 'networkIds'],
    'Config files': ['configFiles', 'configs', 'secrets'],
    Security: ['securitySpec', 'readOnlyRoot', 'user'],
  },
  script: {},
  stack: {},
  workflow: {},
  dashboard: { Widgets: ['widgets'] },
  build: {
    Source: ['gitRepositoryId', 'branch', 'contextPath', 'dockerfilePath', 'target'],
    Runner: ['builderKind', 'platformId', 'buildAgentPoolId', 'timeoutSeconds'],
    Image: ['imageRepository', 'tagTemplates', 'registryId', 'pushToRegistry'],
    'Build secrets': ['buildSecrets'],
  },
  access: {
    Membership: ['teamIds', 'memberActorIds'],
    Roles: ['roleIds'],
    Overrides: ['resourceAccesses'],
    Permissions: ['permissions'],
  },
  protections: { 'Resource limits': ['restrictLimits', 'maxNanoCpus', 'maxMemoryBytes'] },
  backup: {
    Source: ['sourceType', 'sourceKey', 'backupRepositoryId'],
    Schedule: ['cron', 'timeZone', 'keepLastSuccessful', 'timeoutSeconds'],
  },
} satisfies Record<string, Record<string, string[]>>;

type Kind = keyof typeof groups;
type Fields = Record<string, unknown>;

function isRecord(value: unknown): value is Fields {
  return !!value && typeof value === 'object' && !Array.isArray(value);
}

// Work only with the recorded public snapshot. The resource may have changed or been deleted.
function sections(kind: Kind, snapshot: unknown): Fields {
  if (!isRecord(snapshot)) return {};
  const settings = { ...snapshot };
  delete settings.id;
  const tabs: Fields = { Configuration: settings };
  let fields = settings;
  if (kind === 'workload') {
    delete settings.dockerServiceId;
    if (isRecord(settings.spec)) {
      fields = { ...settings.spec };
      settings.spec = fields;
    }
  }
  if (kind === 'dashboard' && isRecord(settings.configuration)) {
    fields = { ...settings.configuration };
    settings.configuration = fields;
  }
  if (isRecord(fields.webhook) && fields.webhook.secret) {
    fields.webhook = { ...fields.webhook, secret: '********' };
  }
  if (kind === 'script') {
    if (typeof fields.code === 'string') {
      tabs['script.ts'] = fields.code;
      delete fields.code;
    }
    if (typeof fields.defaultArgsJson === 'string') {
      // Preserve exact numeric values and duplicate keys in the recorded JSON.
      tabs.Arguments = fields.defaultArgsJson;
    }
    delete fields.defaultArgsJson;
  }
  if (kind === 'stack' && typeof fields.composeFile === 'string') {
    tabs['compose.yml'] = fields.composeFile;
    delete fields.composeFile;
  }
  if (kind === 'workflow' && typeof fields.yaml === 'string') {
    const { yaml, ...configuration } = fields;
    return { 'workflow.yaml': yaml, Configuration: configuration };
  }
  for (const [label, keys] of Object.entries<string[]>(groups[kind])) {
    const section: Fields = {};
    for (const key of keys) {
      const value = fields[key];
      if (value != null && (!Array.isArray(value) || value.length)) section[key] = value;
      delete fields[key];
    }
    if (Object.keys(section).length) tabs[label] = section;
  }
  if (!Object.keys(settings).length) delete tabs.Configuration;
  return tabs;
}

type Props = {
  kind: Kind;
  title: string;
  value: unknown;
  previous?: unknown;
  applied?: boolean;
};

export function ActivityConfiguration({ kind, title, value, previous, applied }: Props) {
  const [changes, setChanges] = useState(!applied);
  const [selected, setSelected] = useState(kind === 'stack' ? 'compose.yml' : '');
  const comparing = previous != null && changes;
  const { current, before, names, changed } = useMemo(() => {
    const current = sections(kind, value);
    const before = comparing ? sections(kind, previous) : {};
    const names = [...new Set([...Object.keys(current), ...Object.keys(before)])];
    const changed = names.filter((name) => {
      if (!comparing) return true;
      if (typeof current[name] === 'string') return current[name] !== before[name];
      return (
        serializeData(before[name], 'yaml', { sortKeys: true }) !==
        serializeData(current[name], 'yaml', { sortKeys: true })
      );
    });
    // A workflow is one document split across two tabs. Keep both readable
    // even when a save only changed metadata or the canvas layout.
    return { current, before, names: kind === 'workflow' ? names : changed, changed };
  }, [comparing, kind, value, previous]);
  const active = names.includes(selected) ? selected : (changed[0] ?? names[0]);
  const text = typeof (current[active] ?? before[active]) === 'string';
  const language = active === 'Arguments' ? 'json' : active === 'script.ts' ? 'typescript' : 'yaml';
  const viewMode = (applied || kind === 'build') && previous != null;
  return (
    <div className="min-w-0 text-foreground">
      <ActivityConfigurationView
        title={title}
        changesTitle={kind === 'build' ? 'Configuration changes' : undefined}
        comparing={comparing}
        onChange={viewMode ? setChanges : undefined}>
        {names.length > 1 && (
          <WorkloadFileTabs
            tabs={names.map((name) => ({
              name,
              icon: name === 'Configuration' ? Settings : FileCode2,
              selected: name === active,
            }))}
            onSelect={(index) => setSelected(names[index])}
          />
        )}
        {!active ? (
          <p className="text-sm text-muted-foreground">
            {comparing ? 'No configuration changes recorded.' : 'No configuration recorded.'}
          </p>
        ) : comparing && changed.includes(active) ? (
          <MonacoDiff
            key={active}
            title={viewMode ? undefined : kind === 'workflow' ? 'Configuration changes' : title}
            layoutSlot={viewMode ? TabActions : undefined}
            original={before[active] ?? (text ? '' : {})}
            modified={current[active] ?? (text ? '' : {})}
            format={text ? 'text' : 'yaml'}
            sortKeys
            language={language}
          />
        ) : (
          <MonacoEditor
            key={active}
            title={viewMode ? undefined : title}
            language={language}
            value={text ? String(current[active]) : serializeData(current[active], 'yaml', { sortKeys: true })}
            readOnly
            folding
            className="mx-0 my-0 min-h-55"
          />
        )}
      </ActivityConfigurationView>
    </div>
  );
}
