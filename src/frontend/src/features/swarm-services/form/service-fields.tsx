import { useId } from 'react';
import { ResourceSelectorField } from '@/components/custom/common';
import { FolderOpen, Plus, Trash2 } from 'lucide-react';
import { CitadelIcons } from '@/lib/icons';
import {
  SwarmServiceConfigReference,
  SwarmServiceMount,
  MountKind,
  SwarmServicePort,
  PortPublishMode,
  SwarmServiceSecretReference,
} from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Switch } from '@/components/ui/switch';

type SwarmNamedResource = { id: string; name: string };

const rowClass =
  'grid w-full items-end gap-2 border-b border-border/60 pb-3 @2xl/form:grid-cols-[minmax(0,1fr)_auto] @2xl/form:gap-3';
const rowOptionsClass =
  'grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] items-center gap-2 @2xl/form:grid-cols-[7.5rem_7.5rem_auto]';

export const ServicePortsField = ({
  value,
  onChange,
  disabled,
}: {
  value: SwarmServicePort[];
  onChange: (value: SwarmServicePort[]) => void;
  disabled?: boolean;
}) => {
  const id = useId();
  const update = (index: number, patch: Partial<SwarmServicePort>) => {
    const next = [...value];
    next[index] = { ...next[index], ...patch };
    onChange(next);
  };

  return (
    <div className="flex flex-col gap-3">
      {value.map((port, index) => (
        <div key={index} className={rowClass}>
          <div className="grid min-w-0 grid-cols-2 gap-2">
            <label htmlFor={`${id}-target-${index}`} className="grid min-w-0 gap-1 text-xs text-muted-foreground">
              Target
              <Input
                id={`${id}-target-${index}`}
                className="min-w-0 h-(--control-height) text-foreground"
                aria-label={`Target port ${index + 1}`}
                type="number"
                min={1}
                max={65535}
                value={port.targetPort}
                disabled={disabled}
                onChange={(event) => update(index, { targetPort: Number(event.target.value) })}
              />
            </label>
            <label htmlFor={`${id}-published-${index}`} className="grid min-w-0 gap-1 text-xs text-muted-foreground">
              Published
              <Input
                id={`${id}-published-${index}`}
                className="min-w-0 h-(--control-height) text-foreground"
                aria-label={`Published port ${index + 1}`}
                type="number"
                min={1}
                max={65535}
                value={port.publishedPort ?? ''}
                disabled={disabled}
                placeholder="Auto"
                onChange={(event) =>
                  update(index, { publishedPort: event.target.value ? Number(event.target.value) : null })
                }
              />
            </label>
          </div>
          <div className={rowOptionsClass}>
            <Select
              value={port.protocol ?? 'tcp'}
              disabled={disabled}
              onValueChange={(protocol) => update(index, { protocol })}>
              <SelectTrigger className="w-full px-2 gap-1" aria-label={`Protocol ${index + 1}`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="tcp">TCP</SelectItem>
                <SelectItem value="udp">UDP</SelectItem>
                <SelectItem value="sctp">SCTP</SelectItem>
              </SelectContent>
            </Select>
            <Select
              value={port.publishMode ?? PortPublishMode.Ingress}
              disabled={disabled}
              onValueChange={(publishMode: PortPublishMode) => update(index, { publishMode })}>
              <SelectTrigger className="w-full px-2 gap-1" aria-label={`Publish mode ${index + 1}`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={PortPublishMode.Ingress}>Ingress</SelectItem>
                <SelectItem value={PortPublishMode.Host}>Host</SelectItem>
              </SelectContent>
            </Select>
            <Button
              type="button"
              variant="ghost"
              className="text-muted-foreground hover:text-destructive"
              size="icon"
              disabled={disabled}
              onClick={() => onChange(value.filter((_, itemIndex) => itemIndex !== index))}>
              <Trash2 className="h-4 w-4" />
              <span className="sr-only">Remove port</span>
            </Button>
          </div>
        </div>
      ))}
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="self-start"
        disabled={disabled}
        onClick={() =>
          onChange([
            ...value,
            { targetPort: 80, publishedPort: null, protocol: 'tcp', publishMode: PortPublishMode.Ingress },
          ])
        }>
        <Plus className="size-4" />
        Add port
      </Button>
    </div>
  );
};

export const ServiceMountsField = ({
  value,
  onChange,
  disabled,
}: {
  value: SwarmServiceMount[];
  onChange: (value: SwarmServiceMount[]) => void;
  disabled?: boolean;
}) => {
  const id = useId();
  const update = (index: number, patch: Partial<SwarmServiceMount>) => {
    const next = [...value];
    next[index] = { ...next[index], ...patch };
    onChange(next);
  };

  return (
    <div className="flex flex-col gap-3">
      {value.map((mount, index) => (
        <div key={index} className={rowClass}>
          <div className="grid min-w-0 gap-2 @md/form:grid-cols-2">
            <label htmlFor={`${id}-source-${index}`} className="grid min-w-0 gap-1 text-xs text-muted-foreground">
              Source
              <Input
                id={`${id}-source-${index}`}
                className="min-w-0 h-(--control-height) text-foreground"
                aria-label={`Mount source ${index + 1}`}
                value={mount.source}
                disabled={disabled}
                placeholder={mount.kind === MountKind.Bind ? '/host/path' : 'Volume name'}
                onChange={(event) => update(index, { source: event.target.value })}
              />
            </label>
            <label htmlFor={`${id}-path-${index}`} className="grid min-w-0 gap-1 text-xs text-muted-foreground">
              Target path
              <Input
                id={`${id}-path-${index}`}
                className="min-w-0 h-(--control-height) text-foreground"
                aria-label={`Mount target ${index + 1}`}
                value={mount.target}
                disabled={disabled}
                placeholder="/container/path"
                onChange={(event) => update(index, { target: event.target.value })}
              />
            </label>
          </div>
          <div className={rowOptionsClass}>
            <Select value={mount.kind} disabled={disabled} onValueChange={(kind: MountKind) => update(index, { kind })}>
              <SelectTrigger className="w-full px-2 gap-1" aria-label={`Mount type ${index + 1}`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={MountKind.Volume}>
                  <CitadelIcons.Volume aria-hidden="true" className="size-4 text-muted-foreground" />
                  Volume
                </SelectItem>
                <SelectItem value={MountKind.Bind}>
                  <FolderOpen aria-hidden="true" className="size-4 text-muted-foreground" />
                  Bind
                </SelectItem>
              </SelectContent>
            </Select>
            <div className="flex items-center justify-center gap-1.5 whitespace-nowrap text-xs text-muted-foreground">
              <Switch
                aria-label={`Read-only mount ${index + 1}`}
                checked={mount.readOnly ?? false}
                disabled={disabled}
                onCheckedChange={(readOnly) => update(index, { readOnly })}
              />
              Read only
            </div>
            <Button
              type="button"
              variant="ghost"
              className="text-muted-foreground hover:text-destructive"
              size="icon"
              disabled={disabled}
              onClick={() => onChange(value.filter((_, itemIndex) => itemIndex !== index))}>
              <Trash2 className="h-4 w-4" />
              <span className="sr-only">Remove mount</span>
            </Button>
          </div>
        </div>
      ))}
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="self-start"
        disabled={disabled}
        onClick={() => onChange([...value, { kind: MountKind.Volume, source: '', target: '', readOnly: false }])}>
        <Plus className="size-4" />
        Add mount
      </Button>
    </div>
  );
};

export const ServiceReferencesField = ({
  kind,
  resources,
  value,
  onChange,
  disabled,
}: {
  kind: 'secret' | 'config';
  resources: SwarmNamedResource[];
  value: Array<SwarmServiceSecretReference | SwarmServiceConfigReference>;
  onChange: (value: Array<SwarmServiceSecretReference | SwarmServiceConfigReference>) => void;
  disabled?: boolean;
}) => {
  const createReference = (resource: SwarmNamedResource): SwarmServiceSecretReference | SwarmServiceConfigReference =>
    kind === 'secret'
      ? { secretId: resource.id, secretName: resource.name, targetName: resource.name }
      : { configId: resource.id, configName: resource.name, targetName: resource.name };
  const readId = (reference: SwarmServiceSecretReference | SwarmServiceConfigReference) =>
    kind === 'secret'
      ? (reference as SwarmServiceSecretReference).secretId
      : (reference as SwarmServiceConfigReference).configId;
  const updateResource = (index: number, resourceId: string) => {
    const resource = resources.find((item) => item.id === resourceId);
    if (!resource) return;
    const next = [...value];
    next[index] = createReference(resource);
    onChange(next);
  };
  const updateTarget = (index: number, targetName: string) => {
    const next = [...value];
    next[index] = { ...next[index], targetName };
    onChange(next);
  };
  const selected = new Set(value.map(readId));

  return (
    <div className="flex flex-col gap-3">
      {value.map((reference, index) => (
        <div
          key={`${readId(reference)}-${index}`}
          className="flex w-full flex-col gap-2 @2xl/form:flex-row @2xl/form:items-center">
          <ResourceSelectorField
            aria-label={`${kind} ${index + 1}`}
            items={resources}
            selected={
              resources.find((resource) => resource.id === readId(reference)) ?? {
                id: readId(reference),
                name:
                  (kind === 'secret'
                    ? (reference as SwarmServiceSecretReference).secretName
                    : (reference as SwarmServiceConfigReference).configName) || readId(reference),
              }
            }
            allowClear={false}
            isItemDisabled={(resource) => selected.has(resource.id) && resource.id !== readId(reference)}
            disabled={disabled}
            className="min-h-(--control-height) w-full min-w-0 max-w-full @2xl/form:flex-1"
            placeholder={`Select ${kind}`}
            searchPlaceholder={`Search ${kind}s...`}
            onSelect={(resource) => resource && updateResource(index, resource.id)}
          />
          <div className="flex w-full min-w-0 items-center gap-2 @2xl/form:flex-1">
            <Input
              className="min-w-0 h-(--control-height) flex-1"
              aria-label={`${kind} target ${index + 1}`}
              value={reference.targetName}
              disabled={disabled}
              placeholder="Target filename"
              onChange={(event) => updateTarget(index, event.target.value)}
            />
            <Button
              type="button"
              variant="ghost"
              className="text-muted-foreground hover:text-destructive"
              size="icon"
              disabled={disabled}
              onClick={() => onChange(value.filter((_, itemIndex) => itemIndex !== index))}>
              <Trash2 className="h-4 w-4" />
              <span className="sr-only">Remove {kind}</span>
            </Button>
          </div>
        </div>
      ))}
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="self-start"
        disabled={disabled || resources.every((resource) => selected.has(resource.id))}
        onClick={() => {
          const resource = resources.find((item) => !selected.has(item.id));
          if (!resource) return;
          onChange([...value, createReference(resource)]);
        }}>
        <Plus className="size-4" />
        Add {kind}
      </Button>
    </div>
  );
};
