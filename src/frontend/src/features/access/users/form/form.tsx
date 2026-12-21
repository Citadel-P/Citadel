import { CitadelIcons } from '@/lib/icons';
import { Shield } from 'lucide-react';
import { accessOverridesSection, RoleField, TeamField } from '../../access-fields';
import { PasswordFeedback } from '@/components/custom/password-feedback';
import { useSetupContext } from '@/features/setup/setup-context';
import { PatchUserRequest, CreateUserRequest, UserView } from '@/api/generated/api.types';
import {
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSwitch,
  type FieldChange,
  type FieldItemConfig,
} from '@/components/custom/form-builder';
import { extractIds } from '@/components/custom/common';
import { Constants } from '@/lib/constants';
import { useState, useMemo, useCallback } from 'react';
import { useMutate, useSaveResource } from '@/lib/hooks';
import { useParams } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';

type UserInput = CreateUserRequest | PatchUserRequest;

type UserFormResource = Partial<UserView> & Pick<PatchUserRequest, 'teamIds' | 'roleIds'>;

const normalizeUserResource = (resource?: UserFormResource): UserInput => {
  if (!resource) {
    return {} as UserInput;
  }

  return {
    ...resource,
    teamIds: extractIds(resource.teamIds ?? resource.teams),
    roleIds: extractIds(resource.roleIds ?? resource.roles),
  } as UserInput;
};

export const UserForm = ({
  mode,
  resource,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: UserFormResource;
  disabled?: boolean;
}) => {
  const { passwordMinimumLength, passwordMaximumLength } = useSetupContext();
  const id = useParams().id;
  const [update, setUpdate] = useState<Partial<UserInput>>({});
  const formKey = `${mode}:${id ?? 'new'}`;
  const [confirmPasswordState, setConfirmPasswordState] = useState({ key: formKey, value: '' });
  const confirmPassword = confirmPasswordState.key === formKey ? confirmPasswordState.value : '';
  const setConfirmPassword = useCallback(
    (value: string) => setConfirmPasswordState({ key: formKey, value }),
    [formKey],
  );
  const queryClient = useQueryClient();
  const { mutateAsync: createUser } = useMutate('createUser');
  const { mutateAsync: updateUser } = useMutate('updateUser');

  const refreshData = useCallback(() => {
    localStorage.removeItem(`user:${id ?? 'new'}`);
    queryClient.invalidateQueries({ queryKey: ['getUser', { id }] });
  }, [id, queryClient]);

  const { save: handleSave, isPending } = useSaveResource<UserInput, any>({
    mode,
    basePath: 'access/users',
    entityName: 'User',
    onCreate: (payload) => createUser({ data: payload as CreateUserRequest }),
    onUpdate: (payload) => updateUser({ id: id!, data: payload as PatchUserRequest }),
    onRefresh: refreshData,
  });

  const wrappedSave = async (payload: UserInput) => {
    const sanitizedPayload = (() => {
      if (mode !== 'edit') return payload;

      const next = { ...(payload as PatchUserRequest) } as Record<string, unknown>;
      if (typeof next.password === 'string' && next.password.trim().length === 0) {
        delete next.password;
      }
      return next as unknown as UserInput;
    })();

    if (mode === 'add') {
      const pwd = (payload as CreateUserRequest).password ?? '';
      if (confirmPassword !== pwd) return;
    }

    if (mode === 'edit') {
      const pwd = String((payload as PatchUserRequest).password ?? '');
      if (pwd && confirmPassword !== pwd) return;
    }

    const result = await handleSave(sanitizedPayload);
    delete (payload as Partial<CreateUserRequest>).password;
    setConfirmPassword('');
    return result;
  };

  const original = useMemo(() => normalizeUserResource(resource), [resource]);

  const schema = useMemo(
    () => ({
      '': defineSection<UserInput>({
        title: '',
        items: [
          defineGroupField<UserInput>({
            id: 'general',
            navigation: { icon: CitadelIcons.User },
            label: 'General',
            title: 'General',
            description: 'Basic identity and account state.',
            items: [
              ...(mode === 'add'
                ? [
                    defineField<UserInput, 'name'>({
                      key: 'name',
                      label: 'Username',
                      description: 'Provide a unique name to identify this User.',
                      required: true,
                      validate: (v) =>
                        !new RegExp(Constants.validNameIdentifier).test(v) ? 'Invalid name format' : null,
                      render: (value, set) => (
                        <FieldInput value={value ?? ''} onChange={(v) => set({ name: v })} placeholder="john-doe" />
                      ),
                    }),
                  ]
                : []),
              defineField({
                key: 'email',
                label: 'Email',
                required: true,
                validate: (value) => {
                  const email = String(value ?? '').trim();
                  if (!email) return 'Required';
                  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email) ? null : 'Invalid email address';
                },
                render: (value, set) => (
                  <FieldInput
                    type="email"
                    value={value ?? ''}
                    onChange={(v) => set({ email: v })}
                    placeholder="john@example.com"
                  />
                ),
              }),
              defineField({
                key: 'isEnabled',
                label: 'Enabled',
                description: 'Whether this user account is active.',
                render: (value, set) => (
                  <FieldSwitch checked={value ?? true} id="user-is-enabled" onChange={(v) => set({ isEnabled: v })} />
                ),
              }),
            ],
          }),
          defineGroupField<UserInput>({
            id: 'security',
            navigation: { icon: Shield },
            label: 'Security',
            items: [
              defineField<UserInput, 'password'>({
                key: 'password',
                label: 'Password',
                description: mode === 'edit' ? 'Leave blank to keep the current password.' : undefined,
                required: mode === 'add',
                validate: (value) => {
                  const password = String(value ?? '');

                  if (mode === 'add' && !password) return 'Required';
                  if (mode === 'edit' && !password) return null;

                  const length = [...password].length;
                  if (length < passwordMinimumLength)
                    return `Password must be at least ${passwordMinimumLength} characters long`;
                  if (length > passwordMaximumLength)
                    return `Password must be no more than ${passwordMaximumLength} characters long`;
                  return null;
                },
                render: (value, set) => (
                  <div className="space-y-2 max-w-lg">
                    <FieldInput
                      type="password"
                      value={value ?? ''}
                      onChange={(v) => set({ password: v })}
                      placeholder={mode === 'edit' ? 'Leave blank to keep current password' : undefined}
                    />
                    <PasswordFeedback
                      password={value ?? ''}
                      minimumLength={passwordMinimumLength}
                      maximumLength={passwordMaximumLength}
                    />
                  </div>
                ),
              }),
              {
                kind: 'field' as const,
                field: {
                  key: 'confirmPassword' as any,
                  label: 'Repeat Password',
                  validate: () => {
                    const pwd = String((update as Partial<UserInput>).password ?? '');

                    if (mode === 'edit' && !pwd) return null;
                    if (confirmPassword.length === 0) return 'Required';

                    return confirmPassword !== pwd ? 'Passwords do not match' : null;
                  },
                  render: (_value: any, _set: FieldChange<UserInput>) => {
                    const pwd = String((update as Partial<UserInput>).password ?? '');
                    const mismatch = pwd.length > 0 && confirmPassword.length > 0 && confirmPassword !== pwd;
                    return (
                      <div className="flex flex-col gap-1">
                        <FieldInput
                          type="password"
                          value={confirmPassword}
                          onChange={setConfirmPassword}
                          placeholder="Repeat password"
                        />
                        {mismatch && <p className="text-xs text-destructive">Passwords do not match</p>}
                      </div>
                    );
                  },
                },
              } as FieldItemConfig<UserInput>,
            ],
          }),
          defineGroupField<UserInput>({
            id: 'teams',
            navigation: { icon: CitadelIcons.Team },
            label: 'Teams',
            items: [
              defineField<UserInput, 'teamIds'>({
                key: 'teamIds',
                label: 'Teams',
                description: 'Add this user to teams. Users inherit all roles assigned to their teams.',
                render: (value, set) => (
                  <TeamField value={extractIds(value)} onChange={(ids) => set({ teamIds: ids })} />
                ),
              }),
            ],
          }),
          defineGroupField<UserInput>({
            id: 'roles',
            navigation: { icon: CitadelIcons.Role },
            label: 'Roles',
            items: [
              defineField<UserInput, 'roleIds'>({
                key: 'roleIds',
                label: 'Roles',
                description: 'Assign roles directly to this user to define what they can access and manage.',
                render: (value, set) => (
                  <RoleField value={extractIds(value)} onChange={(roleIds) => set({ roleIds })} />
                ),
              }),
            ],
          }),
        ],
      }),
      Advanced: accessOverridesSection(
        'Grant this user direct access to specific resources outside of their team and role assignments.',
      ),
    }),
    [passwordMinimumLength, passwordMaximumLength, mode, confirmPassword, setConfirmPassword, update],
  );

  return (
    <FormShell
      mode={mode}
      schema={schema}
      original={original}
      update={update}
      setUpdate={setUpdate}
      onSave={wrappedSave}
      pending={isPending}
      disabled={disabled}
      draftKey={`user:${id ?? 'new'}`}
      draftVersion={1}
    />
  );
};
