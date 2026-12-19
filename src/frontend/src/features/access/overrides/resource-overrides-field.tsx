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
    <TableCell>
      <Link to={path} className="table-link flex gap-2 items-center max-w-48 sm:max-w-72" title={resourceName}>
        <Icon className="h-3.5 w-3.5 text-muted-foreground" />
        <span className="truncate">{resourceName}</span>
      </Link>
    </TableCell>
  );
};

const ResourceActionsCell = ({ onEdit, onDelete }: { onEdit: () => void; onDelete: () => void }) => (
  <TableCell className="w-px pr-6 text-right">
    <div className="flex items-center justify-end gap-1">
      <Button variant="ghost" size="icon" aria-label="Edit override" onClick={onEdit}>
        <Pencil className="size-4 text-muted-foreground" />
      </Button>
      <Button variant="ghost" size="icon" aria-label="Remove override" onClick={onDelete}>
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
  const [dashboardSearch, setDashboardSearch] = useState('');
  const searchDashboards = useCallback(
    (value: string) => {
      setDashboardSearch(value);
      setDashboardPage(0);
    },
    [setDashboardSearch, setDashboardPage],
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
            search: dashboardSearch,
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
      selectedTypeConfig.readItems(selectedTypeRead.data?.data).map((resource) => ({
        ...resource,
        resourceType: effectiveSelectedType,
      })),
    [selectedTypeRead.data, effectiveSelectedType, selectedTypeConfig],
  );

  const isResourcesLoading = selectedTypeRead.isLoading;
  const resourceNameById = useMemo(
    () => new Map(resources.map((resource) => [resource.id, resource.name] as const)),
    [resources],
  );

  const selectedByResourceKey = draftSelectionsByType[effectiveSelectedType];

  const openDialogWithDraft = (resourceType: OverrideResourceType) => {
    searchDashboards('');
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
                const availableSpecific =
                  row.permissionLevel && matrix
                    ? Object.entries(matrix.specificPermissions)
                        .filter(
                          ([permission]) =>
                            permission !== SpecificPermission.ManageNodeAgents ||
                            (resourceType === ResourceType.Platform &&
                              platforms?.find((platform) => platform.id === row.resourceId)?.type ===
                                PlatformType.DockerSwarm),
                        )
                        .filter(([, minLevel]) => {
                          const levels = [PermissionLevel.Read, PermissionLevel.Write, PermissionLevel.Execute];
                          return (
                            levels.indexOf(minLevel as PermissionLevel) <=
                            levels.indexOf(row.permissionLevel as PermissionLevel)
                          );
                        })
                        .map(([perm]) => perm)
                    : [];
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
                            options={availableSpecific.map((sp) => ({ label: sp, value: sp }))}
                            defaultValue={row.specificPermissions.filter((permission) =>
                              availableSpecific.includes(permission),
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
        <DialogContent className="sm:max-w-225 max-h-[85vh] flex flex-col p-0 ">
          <DialogHeader className="shrink-0 border-b px-6 py-4">
            <DialogTitle>Resource Overrides</DialogTitle>
            <DialogDescription>Select resources and assign direct permissions for this user.</DialogDescription>
          </DialogHeader>

          <div className="space-y-4 flex flex-col flex-1 overflow-hidden px-6 py-2">
            <div className="w-full sm:w-72 sm:ml-auto space-y-1">
              <SelectField
                value={effectiveSelectedType}
                onChange={(next) => setSelectedType(next as OverrideResourceType)}
                options={resourceTypeOptions}
                placeholder="Select resource type"
                allLabel="Resource Type"
                selectableLabel={false}
              />
            </div>

            {selectingDashboards && <SearchField onSearch={searchDashboards} placeholder="Search dashboards…" />}
            <div className="overflow-auto flex-1 min-h-0 max-h-[55vh]">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Resource</TableHead>
                    <TableHead className="w-32">Level</TableHead>
                    <TableHead className="flex-1">Capabilities</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {resources.length === 0 ? (
                    <TableRow>
                      <TableCell colSpan={2} className="text-sm text-muted-foreground">
                        {isResourcesLoading ? 'Loading resources...' : 'No resources found for this type.'}
                      </TableCell>
                    </TableRow>
                  ) : (
                    resources.map((resource) => {
                      const matrix = permissionMatrix[resource.resourceType];
                      if (!matrix) return null;
                      const levels = [PermissionLevel.Read, PermissionLevel.Write, PermissionLevel.Execute];
                      const maxIndex = levels.indexOf(matrix.maximumLevel as PermissionLevel);
                      const currentState = selectedByResourceKey[resource.id];
                      const currentLevel = currentState?.permissionLevel ?? null;
                      const currentSpecific = currentState?.specificPermissions ?? [];
                      const currentLevelIndex = currentLevel ? levels.indexOf(currentLevel) : -1;
                      const availableLevels = levels.filter(
                        (_, i) => i <= maxIndex && (canExpandAccess || i <= currentLevelIndex),
                      );
                      const availableSpecific = !currentLevel
                        ? []
                        : Object.entries(matrix.specificPermissions)
                            .filter(
                              ([permission]) =>
                                permission !== SpecificPermission.ManageNodeAgents ||
                                (resource.resourceType === ResourceType.Platform &&
                                  resource.type === PlatformType.DockerSwarm),
                            )
                            .filter(
                              ([, minLevel]) =>
                                levels.indexOf(minLevel as PermissionLevel) <= levels.indexOf(currentLevel),
                            )
                            .map(([perm]) => perm)
                            .filter(
                              (permission) =>
                                canExpandAccess || currentSpecific.includes(permission as SpecificPermission),
                            );

                      return (
                        <TableRow key={getResourceRowKey(resource.resourceType, resource.id)}>
                          <ResourceLinkCell
                            resourceType={resource.resourceType}
                            resourceId={resource.id}
                            resourceName={resource.name}
                          />
                          <TableCell>
                            <Select
                              value={currentLevel ?? ''}
                              disabled={!canExpandAccess && !currentLevel}
                              onValueChange={(v) =>
                                handleResourcePermissionChange(resource.id, v ? (v as PermissionLevel) : null, [])
                              }>
                              <SelectTrigger className="w-40">
                                <SelectValue placeholder="Select level" />
                              </SelectTrigger>
                              <SelectContent>
                                {availableLevels.map((level) => (
                                  <SelectItem key={level} value={level}>
                                    {level}
                                  </SelectItem>
                                ))}
                              </SelectContent>
                            </Select>
                          </TableCell>
                          <TableCell>
                            {currentLevel && availableSpecific.length > 0 ? (
                              <MultiSelect
                                options={availableSpecific.map((sp) => ({ label: sp, value: sp }))}
                                defaultValue={currentSpecific.filter((permission) =>
                                  availableSpecific.includes(permission),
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
                              <p className="text-xs text-muted-foreground">
                                {currentLevel ? 'No capabilities' : <EmptyValue />}
                              </p>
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
          </div>

          <DialogFooter className="shrink-0 px-6 py-4">
            <Button variant="outline" onClick={() => setDialogOpen(false)}>
              Cancel
            </Button>
            <Button
              onClick={() => {
                onChange(flattenDraftSelections(draftSelectionsByType));
                setDialogOpen(false);
              }}>
              Save
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
};
