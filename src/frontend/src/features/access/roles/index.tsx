import { ResourceReadError } from '@/components/custom/resource-read-error';
import { SearchField } from '@/components/custom/search-field';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { cn } from '@/lib/utils';
import {
  RoleView,
  RoleType,
  ResourceType,
  PermissionLevel,
  SpecificPermission,
  RolePermissionInput,
  PermissionMatrixViewItem,
  LicenseCapability,
} from '@/api/generated/api.types';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Badge } from '@/components/ui/badge';
import { MultiSelect } from '@/components/ui/multi-select';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useLocalStorage, useMutate, useRead } from '@/lib/hooks';
import { Info, LayoutDashboard, Lock, Plus, Loader2, Trash } from 'lucide-react';
import { useState } from 'react';
import { atom, useAtom } from 'jotai';
import { useQueryClient } from '@tanstack/react-query';
import { CitadelIcons } from '@/lib/icons';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { LicensedFeatureDescription } from '@/components/custom/license-feature-indicator';
import { ActivitiesTab } from '@/features/activities';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';

type PermissionMatrix = Record<string, PermissionMatrixViewItem>;

type ResourcePermissionState = {
  permissionLevel: PermissionLevel;
  specificPermissions: SpecificPermission[];
  accessHint?: string;
};

type SelectedPermissions = Record<string, ResourcePermissionState>;

const EMPTY_MATRIX: PermissionMatrix = {};
const PERMISSION_LEVELS: PermissionLevel[] = [PermissionLevel.Read, PermissionLevel.Write, PermissionLevel.Execute];

type ResourceIcon = React.ComponentType<{ className?: string }>;

const createRoleOpenAtom = atom(false);

export const ROLE_PERMISSION_RESOURCES = [
  ResourceType.Dashboard,
  ResourceType.Platform,
  ResourceType.Deployment,
  ResourceType.SwarmService,
  ResourceType.Stack,
  ResourceType.Registry,
  ResourceType.GitRepository,
  ResourceType.Credential,
  ResourceType.Alert,
  ResourceType.AlertChannel,
  ResourceType.Binding,
  ResourceType.Tag,
  ResourceType.BackupPolicy,
  ResourceType.BackupRepository,
  ResourceType.Script,
  ResourceType.Build,
  ResourceType.BuildAgentPool,
] as const;

type RolePermissionResourceType = (typeof ROLE_PERMISSION_RESOURCES)[number];

export const AddRoleButton = () => {
  const [, setOpen] = useAtom(createRoleOpenAtom);
  const { hasCapability } = useLicenseEntitlements();
  const canCreateCustomRoles = hasCapability(LicenseCapability.CustomAccessControl);
  const button = (
    <Button onClick={() => setOpen(true)} className="bg-primary hover:bg-primary/80 text-sm px-2.5 py-2.5">
      <Plus className="h-3 w-3" /> Add Role
    </Button>
  );

  if (canCreateCustomRoles) return button;

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span data-testid="custom-role-license">
          <Button disabled className="bg-primary text-sm px-2.5 py-2.5">
            <Plus className="h-3 w-3" /> Add Role
          </Button>
        </span>
      </TooltipTrigger>
      <TooltipContent className="w-72">
        <LicensedFeatureDescription
          requiredLicense="Team"
          descriptionClassName="text-xs leading-4 text-primary-foreground"
          indicatorClassName="border-primary-foreground/30 bg-primary-foreground/10 text-primary-foreground dark:text-primary-foreground">
          Create custom roles and permission sets.
        </LicensedFeatureDescription>
      </TooltipContent>
    </Tooltip>
  );
};

export const RESOURCE_ICONS: Record<RolePermissionResourceType, ResourceIcon> = {
  [ResourceType.Dashboard]: LayoutDashboard,
  [ResourceType.Platform]: CitadelIcons.Platform,
  [ResourceType.Deployment]: CitadelIcons.Deployment,
  [ResourceType.SwarmService]: CitadelIcons.SwarmService,
  [ResourceType.Stack]: CitadelIcons.Stack,
  [ResourceType.Registry]: CitadelIcons.Registry,
  [ResourceType.GitRepository]: CitadelIcons.GitRepository,
  [ResourceType.Credential]: CitadelIcons.Credential,
  [ResourceType.Alert]: CitadelIcons.AlertRule,
  [ResourceType.AlertChannel]: CitadelIcons.AlertChannel,
  [ResourceType.Binding]: CitadelIcons.Binding,
  [ResourceType.Tag]: CitadelIcons.Tag,
  [ResourceType.BackupPolicy]: CitadelIcons.BackupPolicy,
  [ResourceType.BackupRepository]: CitadelIcons.BackupRepository,
  [ResourceType.Script]: CitadelIcons.Script,
  [ResourceType.Build]: CitadelIcons.Build,
  [ResourceType.BuildAgentPool]: CitadelIcons.BuildAgentPool,
};

const buildPermissionsFromView = (role: RoleView): SelectedPermissions => {
  const result: SelectedPermissions = {};
  for (const perm of role.permissions) {
    if (perm.permissionLevel === PermissionLevel.None) continue;
    result[perm.resourceType] = {
      permissionLevel: perm.permissionLevel,
      specificPermissions: perm.specificPermissions ?? [],
    };
  }
  // Dashboard access is built into Admin and has no stored permission row.
  if (role.roleType === RoleType.System && role.name.toLowerCase() === 'admin') {
    result[ResourceType.Dashboard] = {
      permissionLevel: PermissionLevel.Write,
      specificPermissions: [],
      accessHint:
        'Administrators can manage shared and restricted dashboards. Only owners can access their private dashboards.',
    };
  }
  return result;
};

const buildPermissionInputs = (selected: SelectedPermissions): RolePermissionInput[] =>
  Object.entries(selected).map(([resourceType, state]) => ({
    resourceType: resourceType as ResourceType,
    permissionLevel: state.permissionLevel,
    specificPermissions: state.specificPermissions.length > 0 ? state.specificPermissions : null,
  }));

const updatePermissionState = (
  selected: SelectedPermissions,
  resource: string,
  permissionLevel: PermissionLevel | null,
  specificPermissions: SpecificPermission[],
): SelectedPermissions => {
  const nextSelected = { ...selected };
  if (permissionLevel) {
    nextSelected[resource] = { permissionLevel, specificPermissions };
  } else {
    delete nextSelected[resource];
  }
  return nextSelected;
};

export const Roles = ({ items, isLoading }: { items: RoleView[]; isLoading: boolean }) => {
  const roles = [...(items ?? [])].sort((a, b) => {
    if (a.roleType !== b.roleType) return a.roleType === RoleType.System ? -1 : 1;
    return a.name.localeCompare(b.name);
  });
  const queryClient = useQueryClient();
  const permissionMatrix = useRead('getPermissionMatrix');
  const { mutate: deleteRoles, isPending: isDeletingRole } = useMutate('deleteRoles', {
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['listRoles'] });
    },
  });
  const [isCreateOpen, setCreateOpen] = useAtom(createRoleOpenAtom);

  const [selectedRoleId, setSelectedRoleId] = useLocalStorage<string | null>('access-selected-role-id', null);
  const selectedRole = roles.find((r) => r.id === selectedRoleId) ?? roles[0];

  if (permissionMatrix.error)
    return (
      <ResourceReadError
        error={permissionMatrix.error}
        refetch={permissionMatrix.refetch}
        isFetching={permissionMatrix.isFetching}
      />
    );

  return (
    <div className="flex min-w-0 flex-col items-start gap-4 lg:flex-row">
      <div className="w-full shrink-0 overflow-hidden rounded-lg border lg:w-60 xl:w-68">
        <h2 className="flex items-center gap-2 border-b bg-muted/20 px-3 py-2.5 text-sm font-medium">
          Roles <Badge variant="secondary">{roles.length}</Badge>
        </h2>
        <div className="max-h-48 divide-y overflow-auto lg:max-h-[65dvh]">
          {isLoading ? (
            <div className="p-4 text-center text-sm text-muted-foreground">Loading…</div>
          ) : roles.length === 0 ? (
            <div className="p-4 text-center text-sm text-muted-foreground">No roles found</div>
          ) : (
            roles.map((role) => {
              const selected = selectedRole.id === role.id;
              return (
                <button
                  key={role.id}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => setSelectedRoleId(role.id)}
                  className={cn(
                    'flex w-full items-center gap-2.5 border-l-2 px-3 py-3 text-left text-sm transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
                    selected
                      ? 'border-l-primary bg-primary/5 font-medium text-primary'
                      : 'border-l-transparent hover:bg-accent/40',
                  )}>
                  <CitadelIcons.Role className={cn('size-4 shrink-0', !selected && 'text-muted-foreground')} />
                  <span className="min-w-0 flex-1 truncate" title={role.name}>
                    {role.name}
                  </span>
                  {role.roleType === RoleType.System && (
                    <Badge variant="outline" className="font-normal text-muted-foreground">
                      System
                    </Badge>
                  )}
                </button>
              );
            })
          )}
        </div>
      </div>
      {selectedRole && (
        <RoleDetail
          key={selectedRole.id}
          role={selectedRole}
          permissionMatrix={permissionMatrix.data?.data ?? EMPTY_MATRIX}
          deleting={isDeletingRole}
          onDelete={() => deleteRoles({ data: { ids: [selectedRole.id] } })}
        />
      )}

      <CreateRoleDialog
        open={isCreateOpen}
        onOpenChange={setCreateOpen}
        onCreated={setSelectedRoleId}
        permissionMatrix={permissionMatrix.data?.data ?? EMPTY_MATRIX}
      />
    </div>
  );
};

const RoleDetail = ({
  role,
  permissionMatrix,
  onDelete,
  deleting,
}: {
  role: RoleView;
  permissionMatrix: PermissionMatrix;
  onDelete: () => void;
  deleting: boolean;
}) => {
  const queryClient = useQueryClient();
  const { hasCapability } = useLicenseEntitlements();
  const canExpandPermissions = hasCapability(LicenseCapability.CustomAccessControl);
  const system = role.roleType === RoleType.System;
  const {
    mutate: updatePermissions,
    isPending: saving,
    isError,
  } = useMutate('updateRolePermissions', {
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['listRoles'] }),
  });
  const selectedPermissions = buildPermissionsFromView(role);
  const grants = ROLE_PERMISSION_RESOURCES.flatMap((resource) => selectedPermissions[resource] ?? []);
  const capabilities = grants.reduce((sum, grant) => sum + (grant.specificPermissions?.length ?? 0), 0);

  const handleChange = (
    resource: string,
    permissionLevel: PermissionLevel | null,
    specificPermissions: SpecificPermission[],
  ) => {
    if (system || saving || deleting) return;
    const nextSelected = updatePermissionState(selectedPermissions, resource, permissionLevel, specificPermissions);
    updatePermissions({ id: role.id, data: { permissions: buildPermissionInputs(nextSelected) } });
  };

  return (
    <div className="w-full min-w-0 space-y-3 rounded-lg border p-3 sm:p-4 lg:flex-1">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <h2 className="flex flex-wrap items-center gap-2 text-base font-semibold wrap-anywhere">
            {role.name}
            {system && (
              <Badge variant="secondary">
                <Lock aria-hidden />
                Read-only
              </Badge>
            )}
          </h2>
          <p className="text-xs text-muted-foreground">
            {grants.length} resource {grants.length === 1 ? 'type' : 'types'} · {capabilities}{' '}
            {capabilities === 1 ? 'capability' : 'capabilities'}
            {!system && !canExpandPermissions && ' · Team is required to expand permissions.'}
          </p>
        </div>
        {!system && (
          <ActionWithDialog
            name={role.name}
            title="Delete role"
            targetClassName="flex-none"
            icon={<Trash className="size-4" />}
            iconPosition="left"
            onClick={onDelete}
            disabled={deleting || saving}
            variant="destructive"
          />
        )}
      </div>
      <Tabs defaultValue="permissions" className="w-full">
        <TabsList>
          <TabsTrigger value="permissions">Permissions</TabsTrigger>
          <TabsTrigger value="activities">Activities</TabsTrigger>
        </TabsList>
        <TabsContent value="permissions" className="space-y-3 pt-1">
          {!system && (
            <p role="status" className={cn('text-xs text-muted-foreground', isError && 'text-destructive')}>
              {saving
                ? 'Saving permissions…'
                : isError
                  ? 'Couldn’t save changes. Review the permissions and try again.'
                  : 'Changes save automatically and apply to all resources of each granted type.'}
            </p>
          )}
          <PermissionsMatrixTable
            permissionMatrix={permissionMatrix}
            selectedPermissions={selectedPermissions}
            onPermissionChange={handleChange}
            readOnly={system}
            resetOnFailure={isError}
            disabled={saving || deleting}
            allowExpansion={canExpandPermissions}
          />
        </TabsContent>
        <TabsContent value="activities" className="pt-3">
          <ActivitiesTab resourceId={role.id} resourceType="Role" />
        </TabsContent>
      </Tabs>
    </div>
  );
};

const CreateRoleDialog = ({
  open,
  onOpenChange,
  onCreated,
  permissionMatrix,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (id: string) => void;
  permissionMatrix: PermissionMatrix;
}) => {
  const [roleName, setRoleName] = useState('');
  const queryClient = useQueryClient();
  const { mutate, isPending } = useMutate('createRole', {
    onSuccess: async ({ data }) => {
      await queryClient.invalidateQueries({ queryKey: ['listRoles'] });
      onCreated(data.id);
      onOpenChange(false);
      setRoleName('');
      setSelectedPermissions({});
    },
  });
  const [selectedPermissions, setSelectedPermissions] = useState<SelectedPermissions>({});

  const handlePermissionChange = (
    resource: string,
    permissionLevel: PermissionLevel | null,
    specificPermissions: SpecificPermission[],
  ) => {
    setSelectedPermissions((prev) => updatePermissionState(prev, resource, permissionLevel, specificPermissions));
  };

  const handleCreate = () => {
    const permissions = buildPermissionInputs(selectedPermissions);
    mutate({ data: { name: roleName, permissions } });
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent scrollBody className="h-[min(90dvh,48rem)] sm:max-w-225">
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.Role}>Add Role</DialogTitle>
          <DialogDescription>Grants apply to all resources of each selected type.</DialogDescription>
        </DialogHeader>

        <DialogBody className="flex flex-1 flex-col gap-4">
          <div className="grid grid-cols-1 gap-2 shrink-0">
            <label htmlFor="create-role-name" className="text-sm">
              Role name
            </label>
            <Input
              disabled={isPending}
              id="create-role-name"
              value={roleName}
              onChange={(e) => setRoleName(e.target.value)}
              placeholder="e.g. Deployment Operator"
            />
          </div>

          <PermissionsMatrixTable
            permissionMatrix={permissionMatrix}
            selectedPermissions={selectedPermissions}
            onPermissionChange={handlePermissionChange}
            disabled={isPending}
          />
        </DialogBody>

        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={handleCreate} disabled={!roleName.trim() || isPending || permissionMatrix === EMPTY_MATRIX}>
            Create Role {isPending && <Loader2 className="w-4 h-4 animate-spin mr-1" />}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

const PermissionsMatrixTable = ({
  permissionMatrix,
  selectedPermissions,
  onPermissionChange,
  disabled,
  readOnly = false,
  resetOnFailure,
  allowExpansion = true,
}: {
  permissionMatrix: PermissionMatrix;
  selectedPermissions: SelectedPermissions;
  onPermissionChange: (
    resource: string,
    permissionLevel: PermissionLevel | null,
    specificPermissions: SpecificPermission[],
  ) => void;
  disabled?: boolean;
  readOnly?: boolean;
  resetOnFailure?: boolean;
  allowExpansion?: boolean;
}) => {
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState('all');
  const resources = ROLE_PERMISSION_RESOURCES.filter((resource) => permissionMatrix[resource]);
  const granted = resources.filter((resource) => selectedPermissions[resource]?.permissionLevel);
  const search = query.trim().toLowerCase();
  const matches = (filter === 'granted' ? granted : resources).filter((resource) => {
    const { label, specificPermissionLabels, specificPermissions } = permissionMatrix[resource];
    const capabilities =
      filter === 'granted' || readOnly
        ? (selectedPermissions[resource]?.specificPermissions ?? [])
        : Object.keys(specificPermissions);
    return [label ?? resource, ...capabilities.map((p) => specificPermissionLabels?.[p] ?? p)].some((text) =>
      text.toLowerCase().includes(search),
    );
  });
  return (
    <div className="@container min-w-0 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <SearchField
          className="mb-0 min-w-0 flex-1 basis-60 @xl:max-w-88"
          placeholder="Search resources or capabilities…"
          ariaLabel="Search resources or capabilities"
          onSearch={setQuery}
        />
        <SegmentedControl
          aria-label="Permission filter"
          size="form"
          value={filter}
          onValueChange={setFilter}
          options={[
            {
              value: 'all',
              label: (
                <>
                  All <span className="text-muted-foreground tabular-nums">{resources.length}</span>
                </>
              ),
            },
            {
              value: 'granted',
              label: (
                <>
                  Granted <span className="text-muted-foreground tabular-nums">{granted.length}</span>
                </>
              ),
            },
          ]}
        />
      </div>
      <Table className="table-fixed @max-xl:block">
        <TableHeader className="@max-xl:hidden">
          <TableRow>
            <TableHead className="w-[28%]">Resource</TableHead>
            <TableHead className="w-36">Access level</TableHead>
            <TableHead>Capabilities</TableHead>
          </TableRow>
        </TableHeader>
        {/* Restore the saved chip selection if an immediate change was rejected. */}
        <TableBody key={resetOnFailure ? 'failed' : 'ready'} className="@max-xl:block">
          {!matches.length && (
            <TableRow className="@max-xl:block">
              <TableCell colSpan={3} className="py-6 text-center whitespace-normal text-muted-foreground @max-xl:block">
                {search
                  ? 'No matching resources or capabilities.'
                  : filter === 'granted'
                    ? 'No permissions granted. Select All to see available resources.'
                    : permissionMatrix === EMPTY_MATRIX
                      ? 'Loading permissions…'
                      : 'No permissions available.'}
              </TableCell>
            </TableRow>
          )}
          {matches.map((resource) => (
            <PermissionMatrixRow
              key={resource}
              resource={resource}
              matrixData={permissionMatrix[resource]}
              currentState={selectedPermissions[resource]}
              onPermissionChange={onPermissionChange}
              disabled={disabled}
              readOnly={readOnly}
              allowExpansion={allowExpansion}
            />
          ))}
        </TableBody>
      </Table>
    </div>
  );
};

const PermissionMatrixRow = ({
  resource,
  matrixData,
  currentState,
  onPermissionChange,
  disabled,
  readOnly,
  allowExpansion,
}: {
  resource: RolePermissionResourceType;
  matrixData: PermissionMatrixViewItem;
  currentState?: ResourcePermissionState;
  onPermissionChange: (
    resource: string,
    permissionLevel: PermissionLevel | null,
    specificPermissions: SpecificPermission[],
  ) => void;
  disabled?: boolean;
  readOnly?: boolean;
  allowExpansion: boolean;
}) => {
  const currentLevel = currentState?.permissionLevel ?? null;
  const Icon = RESOURCE_ICONS[resource];
  const currentSpecific = currentState?.specificPermissions ?? [];
  const maxLevel = PERMISSION_LEVELS.indexOf(matrixData.maximumLevel);
  const availableLevels = PERMISSION_LEVELS.filter(
    (_, index) =>
      index <= maxLevel && (allowExpansion || index <= PERMISSION_LEVELS.indexOf(currentLevel ?? PermissionLevel.None)),
  );
  const supports = (permission: SpecificPermission, level: PermissionLevel) => {
    const minimum = matrixData.specificPermissions[permission];
    return minimum != null && PERMISSION_LEVELS.indexOf(minimum) <= PERMISSION_LEVELS.indexOf(level);
  };
  const availableSpecific = currentLevel
    ? (Object.keys(matrixData.specificPermissions) as SpecificPermission[]).filter(
        (permission) => supports(permission, currentLevel) && (allowExpansion || currentSpecific.includes(permission)),
      )
    : [];
  const changeLevel = (value: string) => {
    const level = value === 'NONE' ? null : (value as PermissionLevel);
    onPermissionChange(
      resource,
      level,
      level ? currentSpecific.filter((permission) => supports(permission, level)) : [],
    );
  };

  const label = matrixData.label ?? resource;
  const showCapabilities = currentLevel && (readOnly ? currentSpecific.length > 0 : availableSpecific.length > 0);
  return (
    <TableRow
      className={cn(
        '@max-xl:grid @max-xl:grid-cols-[minmax(0,1fr)_8.25rem] @max-xl:items-center @max-xl:py-1 @max-xl:[&>td]:h-auto',
        currentLevel && !readOnly && 'bg-primary/5 even:bg-primary/5 hover:bg-primary/10',
      )}>
      <TableCell className="whitespace-normal">
        <div className={cn('flex items-center gap-2', currentLevel && 'font-medium')}>
          <Icon className={cn('size-3.5 shrink-0', currentLevel ? 'text-primary' : 'text-muted-foreground')} />
          <span className="wrap-anywhere">{label}</span>
        </div>
      </TableCell>
      <TableCell>
        {readOnly ? (
          <div className="flex items-center gap-1">
            <span className={currentLevel ? 'font-medium' : 'text-muted-foreground'}>{currentLevel ?? 'None'}</span>
            {currentState?.accessHint && (
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    type="button"
                    size="icon-xs"
                    variant="ghost"
                    className="text-muted-foreground"
                    aria-label={`About ${label} access`}>
                    <Info />
                  </Button>
                </TooltipTrigger>
                <TooltipContent className="max-w-64">{currentState.accessHint}</TooltipContent>
              </Tooltip>
            )}
          </div>
        ) : (
          <Select
            value={currentLevel ?? 'NONE'}
            onValueChange={changeLevel}
            disabled={disabled || (!allowExpansion && !currentLevel)}>
            <SelectTrigger
              aria-label={'Access level for ' + label}
              className={currentLevel === null ? 'w-full text-muted-foreground/90' : 'w-full'}>
              <SelectValue placeholder="Select level" />
            </SelectTrigger>
            <SelectContent className="text-xs">
              <SelectItem value="NONE">None</SelectItem>
              {availableLevels.map((level) => (
                <SelectItem key={level} value={level}>
                  {level}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
      </TableCell>
      <TableCell className={showCapabilities ? '@max-xl:col-span-2 @max-xl:min-w-0' : '@max-xl:hidden'}>
        {showCapabilities ? (
          readOnly ? (
            <div className="flex flex-wrap gap-1">
              {currentSpecific.map((sp) => (
                <Badge key={sp} variant="outline" className="max-w-full whitespace-normal wrap-anywhere font-normal">
                  {matrixData.specificPermissionLabels?.[sp] ?? sp}
                </Badge>
              ))}
            </div>
          ) : (
            <MultiSelect
              aria-label={'Capabilities for ' + label}
              minWidth="0px"
              hideClearAll
              className="min-h-(--control-height) py-0.5 [&>div>div:first-child]:min-w-0 [&_[data-slot=badge]]:my-0.5 [&_[data-slot=badge]]:max-w-[calc(100%-0.5rem)]"
              options={availableSpecific.map((sp) => ({
                label: matrixData.specificPermissionLabels?.[sp] ?? sp,
                value: sp,
              }))}
              defaultValue={currentSpecific}
              onValueChange={(values) => onPermissionChange(resource, currentLevel, values as SpecificPermission[])}
              placeholder="Select capabilities"
              maxCount={4}
              animation={0}
              disabled={disabled}
            />
          )
        ) : (
          currentLevel && (
            <span className="text-xs text-muted-foreground whitespace-normal">
              {readOnly ? 'None granted' : 'No capabilities at this level'}
            </span>
          )
        )}
      </TableCell>
    </TableRow>
  );
};
