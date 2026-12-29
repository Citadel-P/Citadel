import { EmptyValue } from '@/features/tags/components';
import {
  ResourceType,
  PlatformType,
  PermissionLevel,
  SpecificPermission,
  RolePermissionInput,
  PermissionMatrixViewItem,
  LicenseCapability,
  DashboardVisibility,
  type DashboardList,
} from '@/api/generated/api.types';
import { MultiSelect } from '@/components/ui/multi-select';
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
import { SelectField } from '@/components/custom/common';
import { SearchField } from '@/components/custom/search-field';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { useRead } from '@/lib/hooks';
import { usePlatformInventory } from '@/lib/context/app-context';
import { CitadelIcons } from '@/lib/icons';
import { Link } from 'react-router';
import { Pencil, Plus, Trash2 } from 'lucide-react';
import { useCallback, useMemo, useState, type ComponentType } from 'react';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import type { KnownResourceName } from '@/api/types';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { LicensedFeatureDescription } from '@/components/custom/license-feature-indicator';

type ResourceItem = {
  id: string;
  name: string;
  type?: PlatformType;
};

const levels = [PermissionLevel.Read, PermissionLevel.Write, PermissionLevel.Execute];

function capabilityOptions(
  matrix: PermissionMatrixViewItem | undefined,
  level: PermissionLevel | null,
  type?: PlatformType,
) {
  if (!matrix || !level) return [];
  return Object.entries(matrix.specificPermissions)
    .filter(([permission, minLevel]) => {
      if (levels.indexOf(minLevel) > levels.indexOf(level)) return false;
      if (permission === SpecificPermission.ManageNodeAgents) return type === PlatformType.DockerSwarm;
      if (permission === SpecificPermission.ManageHostStackFiles) return type === PlatformType.Docker;
      return true;
    })
    .map(([value]) => ({ label: matrix.specificPermissionLabels?.[value] ?? value, value }));
}

export type OverrideResourceType =
  | ResourceType.Platform
  | ResourceType.Deployment
  | ResourceType.SwarmService
  | ResourceType.Stack
  | ResourceType.Credential
  | ResourceType.Registry
  | ResourceType.GitRepository
  | ResourceType.Alert
  | ResourceType.AlertChannel
  | ResourceType.Tag
  | ResourceType.BackupPolicy
  | ResourceType.BackupRepository
  | ResourceType.Script
  | ResourceType.Build
  | ResourceType.Dashboard
  | ResourceType.BuildAgentPool;

type DisplayResourceItem = ResourceItem & {
  resourceType: OverrideResourceType;
};

type ResourceAccessEntry = RolePermissionInput & {
  resourceId: string;
  resourceName?: string | null;
};

type ResourceSelectionMap = Record<
  string,
  { permissionLevel: PermissionLevel | null; specificPermissions: SpecificPermission[]; resourceName?: string | null }
>;
type ResourceDraftSelections = Record<OverrideResourceType, ResourceSelectionMap>;
type OverrideResourceConfig = {
  icon: ComponentType<{ className?: string }>;
  listQuery: KnownResourceName;
  readItems: (data: unknown) => ResourceItem[];
  getEditPath: (resourceId: string) => string;
};

const DASHBOARD_PAGE_SIZE = 50;

export const OVERRIDE_RESOURCE_TYPES: OverrideResourceType[] = [
  ResourceType.Platform,
  ResourceType.Deployment,
  ResourceType.SwarmService,
  ResourceType.Stack,
  ResourceType.Credential,
  ResourceType.Registry,
  ResourceType.GitRepository,
  ResourceType.Alert,
  ResourceType.AlertChannel,
  ResourceType.Tag,
  ResourceType.BackupPolicy,
  ResourceType.BackupRepository,
  ResourceType.Script,
  ResourceType.Build,
  ResourceType.BuildAgentPool,
  ResourceType.Dashboard,
];

const readItemsFrom =
  (propertyName: string) =>
  (data: unknown): ResourceItem[] => {
    const raw = (data as Record<string, unknown> | null | undefined)?.[propertyName];
    return (Array.isArray(raw) ? raw : []) as ResourceItem[];
  };

export const OVERRIDE_RESOURCE_CONFIG = {
  [ResourceType.Dashboard]: {
    icon: CitadelIcons.Dashboard,
    listQuery: 'listDashboards',
    readItems: (data) =>
      ((data as DashboardList | undefined)?.dashboards ?? [])
        .slice(0, DASHBOARD_PAGE_SIZE)
        .filter((dashboard) => dashboard.visibility !== DashboardVisibility.Private),
    getEditPath: (resourceId) => `/dashboards/${resourceId}`,
  },
  [ResourceType.Platform]: {
    icon: CitadelIcons.Platform,
    listQuery: 'listPlatforms',
    readItems: readItemsFrom('platforms'),
    getEditPath: (resourceId) => `/platforms/edit/${resourceId}`,
  },
  [ResourceType.Deployment]: {
    icon: CitadelIcons.Deployment,
    listQuery: 'listDeployments',
    readItems: readItemsFrom('deployments'),
    getEditPath: (resourceId) => `/deployments/edit/${resourceId}`,
  },
  [ResourceType.SwarmService]: {
    icon: CitadelIcons.SwarmService,
    listQuery: 'listManagedSwarmServices',
    readItems: readItemsFrom('swarmServices'),
    getEditPath: (resourceId) => `/swarm-services/edit/${resourceId}`,
  },
  [ResourceType.Stack]: {
    icon: CitadelIcons.Stack,
    listQuery: 'listStacks',
    readItems: readItemsFrom('stacks'),
    getEditPath: (resourceId) => `/stacks/edit/${resourceId}`,
  },
  [ResourceType.Credential]: {
    icon: CitadelIcons.Credential,
    listQuery: 'listCredentials',
    readItems: readItemsFrom('credentials'),
    getEditPath: (resourceId) => `/credentials/edit/${resourceId}`,
  },
  [ResourceType.Registry]: {
    icon: CitadelIcons.Registry,
    listQuery: 'listRegistries',
    readItems: readItemsFrom('registries'),
    getEditPath: (resourceId) => `/registries/edit/${resourceId}`,
  },
  [ResourceType.GitRepository]: {
    icon: CitadelIcons.GitRepository,
    listQuery: 'listGitRepositories',
    readItems: readItemsFrom('gitRepositories'),
    getEditPath: (resourceId) => `/git-repos/edit/${resourceId}`,
  },
  [ResourceType.Alert]: {
    icon: CitadelIcons.AlertRule,
    listQuery: 'listAlertRules',
    readItems: readItemsFrom('alertRules'),
    getEditPath: (resourceId) => `/alert-rules/edit/${resourceId}`,
  },
  [ResourceType.AlertChannel]: {
    icon: CitadelIcons.AlertChannel,
    listQuery: 'listAlertChannels',
    readItems: readItemsFrom('channels'),
    getEditPath: () => '/alert-rules',
  },
  [ResourceType.Tag]: {
    icon: CitadelIcons.Tag,
    listQuery: 'listTags',
    readItems: readItemsFrom('tags'),
    getEditPath: () => '/tags',
  },
  [ResourceType.BackupRepository]: {
    icon: CitadelIcons.BackupRepository,
    listQuery: 'listBackupRepositories',
    readItems: readItemsFrom('repositories'),
    getEditPath: (resourceId) => `/backup-repositories/edit/${resourceId}`,
  },
  [ResourceType.BackupPolicy]: {
    icon: CitadelIcons.BackupPolicy,
    listQuery: 'listBackupPolicies',
    readItems: readItemsFrom('policies'),
    getEditPath: (resourceId) => `/backup-policies/edit/${resourceId}`,
  },
  [ResourceType.Script]: {
    icon: CitadelIcons.Script,
    listQuery: 'listScripts',
    readItems: readItemsFrom('scripts'),
    getEditPath: (resourceId) => `/scripts/edit/${resourceId}`,
  },
  [ResourceType.Build]: {
    icon: CitadelIcons.Build,
    listQuery: 'listBuildProjects',
    readItems: readItemsFrom('projects'),
    getEditPath: (resourceId) => `/builds/edit/${resourceId}`,
  },
  [ResourceType.BuildAgentPool]: {
    icon: CitadelIcons.BuildAgentPool,
    listQuery: 'listBuildAgentPools',
    readItems: readItemsFrom('pools'),
    getEditPath: (resourceId) => `/build-pools/edit/${resourceId}`,
  },
} as const satisfies Record<OverrideResourceType, OverrideResourceConfig>;

const isOverrideResourceType = (resourceType: ResourceType): resourceType is OverrideResourceType =>
  OVERRIDE_RESOURCE_TYPES.includes(resourceType as OverrideResourceType);

const createEmptyDraftSelections = (): ResourceDraftSelections =>
  Object.fromEntries(OVERRIDE_RESOURCE_TYPES.map((resourceType) => [resourceType, {}])) as ResourceDraftSelections;

const buildDraftSelections = (entries: ResourceAccessEntry[]): ResourceDraftSelections => {
  const draft = createEmptyDraftSelections();

  for (const entry of entries) {
    if (!isOverrideResourceType(entry.resourceType)) continue;

    draft[entry.resourceType][entry.resourceId] = {
      permissionLevel: entry.permissionLevel,
      specificPermissions: entry.specificPermissions ?? [],
      resourceName: entry.resourceName,
    };
  }

  return draft;
};

const flattenDraftSelections = (draftSelectionsByType: ResourceDraftSelections): ResourceAccessEntry[] =>
  OVERRIDE_RESOURCE_TYPES.flatMap((resourceType) =>
    Object.entries(draftSelectionsByType[resourceType])
      .filter(([, state]) => state.permissionLevel)
      .map(([resourceId, state]) => ({
        resourceType,
        resourceId,
        resourceName: state.resourceName ?? null,
        permissionLevel: state.permissionLevel!,
        specificPermissions: state.specificPermissions.length > 0 ? state.specificPermissions : null,
      })),
  );

const getResourceRowKey = (resourceType: ResourceType, resourceId: string) => `${resourceType}:${resourceId}`;

const getResourceEditPath = (resourceType: OverrideResourceType, resourceId: string) =>
  OVERRIDE_RESOURCE_CONFIG[resourceType].getEditPath(resourceId);

const rowName = (resourceName: string | null | undefined, resourceId: string) => resourceName ?? resourceId;

const ResourceLinkCell = ({
  resourceType,
  resourceId,
  resourceName,
}: {
  resourceType: OverrideResourceType;
  resourceId: string;
  resourceName: string;
}) => {
  const Icon = OVERRIDE_RESOURCE_CONFIG[resourceType].icon;
  const path = getResourceEditPath(resourceType, resourceId);
  return (
    <TableCell className="min-w-0">
      <Link to={path} className="table-link flex gap-2 items-center max-w-48 sm:max-w-72" title={resourceName}>
        <Icon className="size-3.5 shrink-0 text-muted-foreground" />
        <span className="truncate">{resourceName}</span>
      </Link>
    </TableCell>
  );
};

const ResourceActionsCell = ({ onEdit, onDelete }: { onEdit: () => void; onDelete: () => void }) => (
  <TableCell className="w-px pr-6 text-right">
    <div className="flex items-center justify-end gap-1">
      <Button type="button" variant="ghost" size="icon" aria-label="Edit override" onClick={onEdit}>
        <Pencil className="size-4 text-muted-foreground" />
      </Button>
      <Button type="button" variant="ghost" size="icon" aria-label="Remove override" onClick={onDelete}>
        <Trash2 className="size-4 text-muted-foreground" />
      </Button>
    </div>
  </TableCell>
);

export const ResourceOverridesField = ({
  value,
  onChange,
  serviceAccount = false,
}: {
  value: ResourceAccessEntry[] | null;
  onChange: (next: ResourceAccessEntry[]) => void;
  serviceAccount?: boolean;
}) => {
  const { platforms } = usePlatformInventory();
  const { hasCapability } = useLicenseEntitlements();
  const canExpandAccess = hasCapability(LicenseCapability.CustomAccessControl);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [dashboardPage, setDashboardPage] = useState(0);
  const [search, setSearch] = useState('');
  const searchResources = useCallback(
    (value: string) => {
      setSearch(value.trim());
      setDashboardPage(0);
    },
    [setSearch, setDashboardPage],
  );
  const [selectedType, setSelectedType] = useState<OverrideResourceType>(ResourceType.Platform);
  const [draftSelectionsByType, setDraftSelectionsByType] = useState<ResourceDraftSelections>(() =>
    createEmptyDraftSelections(),
  );

  const entries = useMemo(() => (value ?? []) as ResourceAccessEntry[], [value]);

  const { data: matrixData } = useRead('getPermissionMatrix');
  const permissionMatrix = useMemo(
    () => (matrixData?.data ?? {}) as Record<OverrideResourceType, PermissionMatrixViewItem>,
    [matrixData],
  );

  const resourceTypeOptions = useMemo(
    () =>
      OVERRIDE_RESOURCE_TYPES.filter(
        (resourceType) =>
          permissionMatrix[resourceType] && !(serviceAccount && resourceType === ResourceType.Dashboard),
      ).map((resourceType) => ({
        value: resourceType,
        label: permissionMatrix[resourceType]?.label ?? resourceType,
        icon: OVERRIDE_RESOURCE_CONFIG[resourceType].icon,
      })),
    [permissionMatrix, serviceAccount],
  );

  const effectiveSelectedType = useMemo<OverrideResourceType>(() => {
    const exists = resourceTypeOptions.some((option) => option.value === selectedType);
    if (exists) return selectedType;
    return (resourceTypeOptions[0]?.value as OverrideResourceType | undefined) ?? ResourceType.Platform;
  }, [resourceTypeOptions, selectedType]);

  const selectedTypeConfig = OVERRIDE_RESOURCE_CONFIG[effectiveSelectedType];
  const selectingDashboards = effectiveSelectedType === ResourceType.Dashboard;
  const selectedTypeRead = useRead(
    selectedTypeConfig.listQuery,
    selectingDashboards
      ? {
          query: {
            search,
            limit: DASHBOARD_PAGE_SIZE + 1,
            offset: dashboardPage * DASHBOARD_PAGE_SIZE,
          },
        }
      : undefined,
    { enabled: dialogOpen },
  );
  const hasNextDashboardPage =
    selectingDashboards &&
    ((selectedTypeRead.data?.data as DashboardList | undefined)?.dashboards?.length ?? 0) > DASHBOARD_PAGE_SIZE;

  const resources = useMemo<DisplayResourceItem[]>(
    () =>
      selectedTypeConfig
        .readItems(selectedTypeRead.data?.data)
        .filter(
          (resource) =>
            selectingDashboards ||
            !search ||
            rowName(resource.name, resource.id).toLowerCase().includes(search.toLowerCase()),
        )
        .map((resource) => ({ ...resource, resourceType: effectiveSelectedType })),
    [selectedTypeRead.data, effectiveSelectedType, selectedTypeConfig, selectingDashboards, search],
  );

  const isResourcesLoading = selectedTypeRead.isLoading;
  const resourceNameById = useMemo(
    () => new Map(resources.map((resource) => [resource.id, resource.name] as const)),
    [resources],
  );

  const selectedByResourceKey = draftSelectionsByType[effectiveSelectedType];
  const grantCount = Object.values(draftSelectionsByType).reduce(
    (total, grants) => total + Object.keys(grants).length,
    0,
  );

  const openDialogWithDraft = (resourceType: OverrideResourceType) => {
    searchResources('');
    setSelectedType(resourceType);
    setDraftSelectionsByType(buildDraftSelections(entries));
    setDialogOpen(true);
  };

  const handleResourcePermissionChange = (
    resourceId: string,
    permissionLevel: PermissionLevel | null,
    specificPermissions: SpecificPermission[],
  ) => {
    setDraftSelectionsByType((prev) => {
      const currentTypeSelections = { ...prev[effectiveSelectedType] };
      if (permissionLevel) {
        const existingName = currentTypeSelections[resourceId]?.resourceName;
        currentTypeSelections[resourceId] = {
          permissionLevel,
          specificPermissions,
          resourceName: existingName ?? resourceNameById.get(resourceId) ?? null,
        };
      } else {
        delete currentTypeSelections[resourceId];
      }

      return {
        ...prev,
        [effectiveSelectedType]: currentTypeSelections,
      };
    });
  };

  const handleEditRow = (resourceType: ResourceType) => {
    if (!isOverrideResourceType(resourceType)) return;
    openDialogWithDraft(resourceType);
  };

  return (
    <div className="space-y-3">
      <Button
        type="button"
        variant="outline"
        className="w-full max-w-lg flex flex-row gap-2"
        disabled={!canExpandAccess}
        aria-describedby={!canExpandAccess ? 'resource-overrides-license' : undefined}
        onClick={() => openDialogWithDraft(effectiveSelectedType)}>
        <Plus className="h-3 w-3" /> Grant Access
      </Button>
      {!canExpandAccess ? (
        <div id="resource-overrides-license">
          <LicensedFeatureDescription requiredLicense="Team">
            Create resource-specific grants. Existing overrides can still be reduced or removed.
          </LicensedFeatureDescription>
        </div>
      ) : null}

      {entries.length > 0 && (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Resource</TableHead>
              <TableHead className="w-32">Level</TableHead>
              <TableHead className="flex-1">Capabilities</TableHead>
              <TableHead className="w-px pr-6 text-right">Action</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {Array.from(
              entries.reduce((grouped, entry) => {
                const key = `${entry.resourceType}:${entry.resourceId}`;
                const existing = grouped.get(key);
                if (!existing) {
                  grouped.set(key, {
                    resourceType: entry.resourceType,
                    resourceId: entry.resourceId,
                    resourceName: entry.resourceName,
                    permissionLevel: entry.permissionLevel,
                    specificPermissions: entry.specificPermissions ?? [],
                  });
                } else if (!existing.resourceName && entry.resourceName) {
                  existing.resourceName = entry.resourceName;
                }
                return grouped;
              }, new Map<string, { resourceType: ResourceType; resourceId: string; resourceName?: string | null; permissionLevel: PermissionLevel; specificPermissions: SpecificPermission[] }>()),
            )
              .map(([, row]) => row)
              .sort((a, b) => {
                if (a.resourceType !== b.resourceType) {
                  return a.resourceType.localeCompare(b.resourceType);
                }
                const aName = rowName(a.resourceName, a.resourceId);
                const bName = rowName(b.resourceName, b.resourceId);
                return aName.localeCompare(bName);
              })
              .map((row) => {
                const resourceType = row.resourceType as OverrideResourceType;
                const resourceName = rowName(row.resourceName, row.resourceId);
                const matrix = permissionMatrix[resourceType];
                const platformType =
                  resourceType === ResourceType.Platform
                    ? platforms?.find((platform) => platform.id === row.resourceId)?.type
                    : undefined;
                const availableSpecific = capabilityOptions(matrix, row.permissionLevel, platformType);
                return (
                  <TableRow key={getResourceRowKey(row.resourceType, row.resourceId)}>
                    <ResourceLinkCell
                      resourceType={resourceType}
                      resourceId={row.resourceId}
                      resourceName={resourceName}
                    />
                    <TableCell>
                      <Select value={row.permissionLevel ?? ''} disabled>
                        <SelectTrigger className="w-full max-w-full">
                          <SelectValue placeholder="Select level" />
                        </SelectTrigger>
                        <SelectContent>
                          {row.permissionLevel && (
                            <SelectItem value={row.permissionLevel}>{row.permissionLevel}</SelectItem>
                          )}
                        </SelectContent>
                      </Select>
                    </TableCell>
                    <TableCell>
                      {row.permissionLevel && availableSpecific.length > 0 ? (
                        <div className="w-full min-w-0 max-w-full">
                          <MultiSelect
                            options={availableSpecific}
                            defaultValue={row.specificPermissions.filter((permission) =>
                              availableSpecific.some(({ value }) => value === permission),
                            )}
                            placeholder="Select capabilities"
                            onValueChange={() => {}}
                            maxCount={3}
                            animation={0}
                            disabled
                          />
                        </div>
                      ) : (
                        <p className="text-xs text-muted-foreground">
                          {row.permissionLevel ? 'No capabilities' : <EmptyValue />}
                        </p>
                      )}
                    </TableCell>
                    <ResourceActionsCell
                      onEdit={() => handleEditRow(row.resourceType)}
                      onDelete={() =>
                        onChange(
                          entries.filter(
                            (entry) =>
                              !(entry.resourceType === row.resourceType && entry.resourceId === row.resourceId),
                          ),
                        )
                      }
                    />
                  </TableRow>
                );
              })}
          </TableBody>
        </Table>
      )}

      <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
        <DialogContent scrollBody className="sm:max-w-208">
          <DialogHeader>
            <DialogTitle icon={CitadelIcons.Access}>Resource Overrides</DialogTitle>
            <DialogDescription>
              Select <strong>None</strong> to keep only inherited access.
            </DialogDescription>
          </DialogHeader>

          <DialogBody className="space-y-3">
            <div className="flex flex-col gap-2 sm:flex-row">
              <SelectField
                aria-label="Resource type"
                className="sm:w-64"
                value={effectiveSelectedType}
                onChange={(next) => {
                  searchResources('');
                  setSelectedType(next as OverrideResourceType);
                }}
                options={resourceTypeOptions}
                placeholder="Select resource type"
                allLabel="Resource Type"
                selectableLabel={false}
              />
              <SearchField
                key={effectiveSelectedType}
                className="mb-0 min-w-0 flex-1"
                onSearch={searchResources}
                placeholder="Search by name…"
              />
            </div>

            <div className="[&>[data-slot=table-container]]:max-h-[50dvh]">
              <Table className="table-fixed max-md:block">
                <TableHeader className="sticky top-0 z-10 bg-sidebar max-md:hidden">
                  <TableRow>
                    <TableHead className="w-[30%]">Resource</TableHead>
                    <TableHead className="w-36">Access level</TableHead>
                    <TableHead>Capabilities</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody className="max-md:block">
                  {resources.length === 0 ? (
                    <TableRow className="max-md:block">
                      <TableCell
                        colSpan={3}
                        className="text-center text-sm text-muted-foreground max-md:flex max-md:items-center max-md:justify-center">
                        {isResourcesLoading
                          ? 'Loading resources…'
                          : selectedTypeRead.isError
                            ? 'Could not load resources.'
                            : search
                              ? 'No matching resources.'
                              : 'No resources found for this type.'}
                      </TableCell>
                    </TableRow>
                  ) : (
                    resources.map((resource) => {
                      const matrix = permissionMatrix[resource.resourceType];
                      if (!matrix) return null;
                      const maxIndex = levels.indexOf(matrix.maximumLevel as PermissionLevel);
                      const currentState = selectedByResourceKey[resource.id];
                      const currentLevel = currentState?.permissionLevel ?? null;
                      const currentSpecific = currentState?.specificPermissions ?? [];
                      const currentLevelIndex = currentLevel ? levels.indexOf(currentLevel) : -1;
                      const availableLevels = levels.filter(
                        (_, i) => i <= maxIndex && (canExpandAccess || i <= currentLevelIndex),
                      );
                      const availableSpecific = capabilityOptions(matrix, currentLevel, resource.type).filter(
                        ({ value }) => canExpandAccess || currentSpecific.includes(value as SpecificPermission),
                      );

                      const showCapabilities = currentLevel && availableSpecific.length > 0;
                      return (
                        <TableRow
                          key={getResourceRowKey(resource.resourceType, resource.id)}
                          className="max-md:grid max-md:grid-cols-[minmax(0,1fr)_8.5rem] max-md:items-center max-md:py-1 max-md:[&>td]:h-auto">
                          <ResourceLinkCell
                            resourceType={resource.resourceType}
                            resourceId={resource.id}
                            resourceName={resource.name}
                          />
                          <TableCell>
                            <Select
                              value={currentLevel ?? 'NONE'}
                              disabled={!canExpandAccess && !currentLevel}
                              onValueChange={(v) => {
                                const level = v === 'NONE' ? null : (v as PermissionLevel);
                                const allowed = capabilityOptions(matrix, level, resource.type);
                                handleResourcePermissionChange(
                                  resource.id,
                                  level,
                                  currentSpecific.filter((permission) =>
                                    allowed.some((option) => option.value === permission),
                                  ),
                                );
                              }}>
                              <SelectTrigger
                                aria-label={`Access level for ${resource.name}`}
                                className={currentLevel ? 'w-full' : 'w-full text-muted-foreground'}>
                                <SelectValue />
                              </SelectTrigger>
                              <SelectContent>
                                <SelectItem value="NONE">None</SelectItem>
                                {availableLevels.map((level) => (
                                  <SelectItem key={level} value={level}>
                                    {level}
                                  </SelectItem>
                                ))}
                              </SelectContent>
                            </Select>
                          </TableCell>
                          <TableCell
                            className={showCapabilities ? 'max-md:col-span-2 max-md:min-w-0' : 'max-md:hidden'}>
                            {showCapabilities ? (
                              <MultiSelect
                                aria-label={`Capabilities for ${resource.name}`}
                                className="min-h-(--control-height) py-0.5 [&>div>div:first-child]:min-w-0 [&_[data-slot=badge]]:my-0.5 [&_[data-slot=badge]]:max-w-[calc(100%-0.5rem)]"
                                minWidth="0px"
                                hideClearAll
                                options={availableSpecific}
                                defaultValue={currentSpecific.filter((permission) =>
                                  availableSpecific.some(({ value }) => value === permission),
                                )}
                                onValueChange={(v) =>
                                  handleResourcePermissionChange(resource.id, currentLevel, v as SpecificPermission[])
                                }
                                placeholder="Select capabilities"
                                maxCount={3}
                                animation={0}
                                disabled={isResourcesLoading}
                              />
                            ) : (
                              <span className="text-xs text-muted-foreground">
                                {currentLevel ? 'No capabilities' : <EmptyValue />}
                              </span>
                            )}
                          </TableCell>
                        </TableRow>
                      );
                    })
                  )}
                </TableBody>
              </Table>
            </div>
            {selectingDashboards && (dashboardPage > 0 || hasNextDashboardPage) && (
              <div className="flex items-center justify-center gap-2">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={dashboardPage === 0}
                  onClick={() => setDashboardPage(dashboardPage - 1)}>
                  Previous
                </Button>
                <span className="text-sm">Page {dashboardPage + 1}</span>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={!hasNextDashboardPage}
                  onClick={() => setDashboardPage(dashboardPage + 1)}>
                  Next
                </Button>
              </div>
            )}
          </DialogBody>

          <DialogFooter className="flex-row flex-wrap items-center justify-end">
            <span className="mr-auto text-xs text-muted-foreground max-sm:basis-full" aria-live="polite">
              {grantCount} {grantCount === 1 ? 'resource' : 'resources'} selected
            </span>
            <Button type="button" variant="outline" onClick={() => setDialogOpen(false)}>
              Cancel
            </Button>
            <Button
              type="button"
              onClick={() => {
                onChange(flattenDraftSelections(draftSelectionsByType));
                setDialogOpen(false);
              }}>
              Apply to form
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
};
