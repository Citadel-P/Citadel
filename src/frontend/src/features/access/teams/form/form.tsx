import { CitadelIcons } from '@/lib/icons';
import { ClipboardList } from 'lucide-react';
import { accessOverridesSection, RoleField } from '../../access-fields';
import { TeamView, CreateTeamRequest, PatchTeamRequest } from '@/api/generated/api.types';
import {
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSwitch,
} from '@/components/custom/form-builder';
import { IdSearchMultiSelectField, extractIds } from '@/components/custom/common';
import { Constants } from '@/lib/constants';
import { useState, useMemo, useCallback } from 'react';
import { useMutate, useSaveResource } from '@/lib/hooks';
import { useParams } from 'react-router';
import { useDebounce } from '@/hooks/useDebounce';
import { useQueryClient } from '@tanstack/react-query';
import { useUsersList } from '../../users/hooks/useUsersList';

type TeamInput = CreateTeamRequest | PatchTeamRequest;

type TeamFormResource = Partial<TeamView> & Pick<PatchTeamRequest, 'userIds' | 'roleIds'>;

const normalizeTeamResource = (resource?: TeamFormResource): TeamInput => {
  if (!resource) {
    return {} as TeamInput;
  }

  return {
    ...resource,
    userIds: extractIds(resource.userIds ?? resource.users),
    roleIds: extractIds(resource.roleIds ?? resource.roles),
  } as TeamInput;
};

const UserMultiSelectField = ({ value, onChange }: { value: string[] | null; onChange: (ids: string[]) => void }) => {
  const [userSearch, setUserSearch] = useState('');
  const debouncedSearch = useDebounce(userSearch, 300);
  const { pagedUsers, isLoading } = useUsersList(debouncedSearch || undefined, 20);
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
      searchValue={userSearch}
      onSearchValueChange={setUserSearch}
      loadingPlaceholder="Loading users..."
      selectPlaceholder="Select users..."
      searchingEmptyIndicator="Searching users..."
      emptyIndicator="No users found."
    />
  );
};

export const TeamForm = ({
  mode,
  resource,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: TeamFormResource;
  disabled?: boolean;
}) => {
  const id = useParams().id;
  const [update, setUpdate] = useState<Partial<TeamInput>>({});
  const queryClient = useQueryClient();
  const { mutateAsync: createTeam } = useMutate('createTeam');
  const { mutateAsync: updateTeam } = useMutate('updateTeam');

  const refreshData = useCallback(() => {
    localStorage.removeItem(`team:${id ?? 'new'}`);
    queryClient.invalidateQueries({ queryKey: ['getTeam', { id }] });
  }, [id, queryClient]);

  const { save: handleSave, isPending } = useSaveResource<TeamInput, any>({
    mode,
    basePath: 'access/teams',
    entityName: 'Team',
    onCreate: (payload) => createTeam({ data: payload as CreateTeamRequest }),
    onUpdate: (payload) => updateTeam({ id: id!, data: payload as PatchTeamRequest }),
    onRefresh: refreshData,
  });

  const original = useMemo(() => normalizeTeamResource(resource), [resource]);

  const schema = useMemo(
    () => ({
      '': defineSection<TeamInput>({
        title: '',
        items: [
          defineGroupField<TeamInput>({
            id: 'general',
            navigation: { icon: ClipboardList },
            label: 'General',
            title: 'General',
            items: [
              ...(mode === 'add'
                ? [
                    defineField<TeamInput, 'name'>({
                      key: 'name',
                      label: 'Team Name',
                      inlineDescription: true,
                      description: 'Provide a unique name to identify this team.',
                      required: true,
                      validate: (v) =>
                        !new RegExp(Constants.validNameIdentifier).test(v) ? 'Invalid name format' : null,
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          onChange={(v) => set({ name: v })}
                          placeholder="platform-operators"
                        />
                      ),
                    }),
                  ]
                : []),

              defineField({
                key: 'isEnabled',
                label: 'Enabled',
                inlineDescription: true,
                description: 'Whether this team is active and can be assigned permissions.',
                render: (value, set) => (
                  <FieldSwitch checked={value ?? true} id="team-is-enabled" onChange={(v) => set({ isEnabled: v })} />
                ),
              }),
            ],
          }),
          defineGroupField<TeamInput>({
            id: 'roles',
            navigation: { icon: CitadelIcons.Role },
            label: 'Roles',
            items: [
              defineField<TeamInput, 'roleIds'>({
                key: 'roleIds',
                label: 'Roles',
                inlineDescription: true,
                description: 'Grant roles to all team members.',
                render: (value, set) => (
                  <RoleField value={extractIds(value)} onChange={(roleIds) => set({ roleIds })} />
                ),
              }),
            ],
          }),
          defineGroupField<TeamInput>({
            id: 'users',
            navigation: { icon: CitadelIcons.User },
            label: 'Users',
            items: [
              defineField<TeamInput, 'userIds'>({
                key: 'userIds',
                label: 'Users',
                inlineDescription: true,
                description: 'Members inherit the team’s roles and overrides.',
                render: (value, set) => (
                  <UserMultiSelectField value={extractIds(value)} onChange={(ids) => set({ userIds: ids })} />
                ),
              }),
            ],
          }),
        ],
      }),
      Advanced: accessOverridesSection(
        'Grant this team direct access to specific resources outside of its role assignments.',
      ),
    }),
    [mode],
  );

  return (
    <FormShell
      mode={mode}
      schema={schema}
      original={original}
      update={update}
      setUpdate={setUpdate}
      onSave={handleSave}
      pending={isPending}
      disabled={disabled}
      draftKey={`team:${id ?? 'new'}`}
      draftVersion={1}
    />
  );
};
