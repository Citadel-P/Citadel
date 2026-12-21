import { SlidersHorizontal } from 'lucide-react';
import type { SectionConfig } from '@/components/custom/form-builder';
import { ResourceOverridesField } from './overrides/resource-overrides-field';
import { useState, useMemo } from 'react';
import { LicenseCapability, RoleType, type ResourceAccessInput } from '@/api/generated/api.types';
import { IdSearchMultiSelectField } from '@/components/custom/common';
import { LicenseFeatureIndicator } from '@/components/custom/license-feature-indicator';
import { MultiSelect } from '@/components/ui/multi-select';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { useDebounce } from '@/hooks/useDebounce';
import { useRead } from '@/lib/hooks';
import { useTeamsList } from './teams/hooks/useTeamsList';

type FieldProps = { value: string[]; onChange: (ids: string[]) => void };

export const TeamField = ({ value, onChange }: FieldProps) => {
  const [search, setSearch] = useState('');
  const debounced = useDebounce(search, 300);
  const { pagedUsers, isLoading } = useTeamsList(debounced || undefined, 20);
  const options = useMemo(
    () => (pagedUsers?.items ?? []).map((team) => ({ label: team.name, value: team.id })),
    [pagedUsers],
  );
  return (
    <IdSearchMultiSelectField
      value={value}
      onChange={onChange}
      options={options}
      isLoading={isLoading}
      searchValue={search}
      onSearchValueChange={setSearch}
      selectPlaceholder="Select teams..."
      loadingPlaceholder="Loading teams..."
      searchingEmptyIndicator="Searching teams..."
      emptyIndicator="No teams found."
    />
  );
};

export function RoleField({ value, onChange }: FieldProps) {
  const { hasCapability } = useLicenseEntitlements();
  const canAssignCustomRoles = hasCapability(LicenseCapability.CustomAccessControl);

  const { data: rolesData, isLoading: rolesLoading } = useRead('listRoles');
  const roleOptions = useMemo(
    () =>
      (rolesData?.data?.roles ?? []).map((role) => {
        const requiresTeamLicense = role.roleType === RoleType.Custom && !canAssignCustomRoles;
        return {
          label: role.name,
          value: role.id,
          disabled: requiresTeamLicense,
          disabledReason: requiresTeamLicense ? 'Requires a Team license' : undefined,
          trailing: requiresTeamLicense ? <LicenseFeatureIndicator edition="Team" /> : undefined,
        };
      }),
    [canAssignCustomRoles, rolesData],
  );

  return (
    <div className="max-w-lg">
      <MultiSelect
        options={roleOptions}
        defaultValue={value}
        onValueChange={onChange}
        placeholder={rolesLoading ? 'Loading...' : 'Select roles...'}
        disabled={rolesLoading}
        maxCount={5}
        animation={0}
        resetOnDefaultValueChange
      />
    </div>
  );
}

type AccessFields = { resourceAccesses: ResourceAccessInput[] };

export function accessOverridesSection(description: string) {
  return {
    title: 'Advanced',
    items: [
      {
        kind: 'field',
        field: {
          key: 'resourceAccesses',
          navigation: { icon: SlidersHorizontal },
          label: 'Overrides',
          description,
          render: (value: ResourceAccessInput[] | null, set: (patch: AccessFields) => void) => (
            <ResourceOverridesField
              value={value ?? []}
              onChange={(entries) =>
                set({
                  resourceAccesses: entries.map((entry) => ({
                    ...entry,
                    specificPermissions: entry.specificPermissions ?? [],
                  })),
                })
              }
            />
          ),
        },
      },
    ],
  } satisfies SectionConfig<AccessFields>;
}
