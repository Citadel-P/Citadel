import { AccountCard, AppearanceRow } from './overview';
import { OverviewCard, OverviewRow } from '@/components/custom/overview-card';
import { SaveCheck } from '@/components/custom/save-check';
import { useSaveConfirmation } from '@/hooks/useSaveConfirmation';
import { PasswordFeedback } from '@/components/custom/password-feedback';
import { Timestamp } from '@/components/custom/timestamp';
import { useSetupContext } from '@/features/setup/setup-context';
import {
  CurrentProfileView,
  PatchUserPreferencesRequest,
  UserDateTimeFormat,
  UserDateDisplay,
  UserPreferencesView,
  UserSessionSummaryView,
} from '@/api/generated/api.types';
import { FieldSegmentedControl } from '@/components/custom/form-controls';
import { ResourceReadError, type ResourceReadState } from '@/components/custom/resource-read-error';
import { getBrowserTimezone, TimezoneSelectField } from '@/components/custom/timezone-select';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Skeleton } from '@/components/ui/skeleton';
import { Constants } from '@/lib/constants';
import { useMutate, useRead } from '@/lib/hooks';
import { useQueryClient } from '@tanstack/react-query';
import { ChevronDown, KeyRound, Laptop, RefreshCw, Pencil } from 'lucide-react';
import { FormEvent, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { ProfileDateFormatter } from './utils';
import { ProfileMfaCommand, ProfileMfaStatusBadge } from './mfa/profile-mfa';

const DATE_TIME_FORMAT_OPTIONS = [
  { value: UserDateTimeFormat.System, label: 'System' },
  { value: UserDateTimeFormat.TwentyFourHour, label: '24-hour' },
  { value: UserDateTimeFormat.TwelveHour, label: '12-hour' },
];

const DATE_DISPLAY_OPTIONS = [
  { value: UserDateDisplay.Relative, label: 'Relative' },
  { value: UserDateDisplay.Exact, label: 'Exact' },
];

type ConfirmSessionAction = { type: 'session'; session: UserSessionSummaryView } | { type: 'other-sessions' };

export function ProfileForm({
  profile,
  preferences,
  preferencesError,
  formatDate,
}: {
  profile: CurrentProfileView;
  preferences?: UserPreferencesView;
  preferencesError?: ResourceReadState;
  formatDate: ProfileDateFormatter;
}) {
  const { isSharedAccount, canChangePassword, canUseLocalPasswordMfa } = profile.authentication;

  return (
    <>
      <div className="grid min-w-0 gap-(--section-gap) xl:grid-cols-2">
        <AccountCard profile={profile} formatDate={formatDate}>
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="min-w-0 text-sm font-medium wrap-anywhere">{profile.displayName}</h3>
            {profile.authorization.isAdministrator && <Badge variant="outline">Administrator</Badge>}
            {!isSharedAccount && <EditDisplayName current={profile.displayName} />}
          </div>
        </AccountCard>
        {preferencesError && !preferences ? (
          <OverviewCard title="Preferences">
            <div className="py-3">
              <ResourceReadError
                error={preferencesError.error}
                refetch={preferencesError.refetch}
                isFetching={preferencesError.isFetching}
              />
            </div>
          </OverviewCard>
        ) : (
          <Preferences preferences={preferences} />
        )}
      </div>
      <OverviewCard title="Security">
        <OverviewRow
          label="Password"
          description={
            isSharedAccount
              ? 'This account is shared. The operator manages its name and password.'
              : canChangePassword
                ? 'Changing your password signs out your other sessions.'
                : 'Your password is managed by your identity provider.'
          }>
          {!isSharedAccount && canChangePassword && (
            <div>
              <PasswordCommand />
            </div>
          )}
        </OverviewRow>
        <OverviewRow
          label={
            <>
              Two-factor authentication <ProfileMfaStatusBadge canUseLocalPassword={canUseLocalPasswordMfa} />
            </>
          }
          description={
            isSharedAccount
              ? 'Two-factor authentication changes are disabled for this shared account.'
              : canUseLocalPasswordMfa
                ? 'Use an authenticator app and recovery codes for password sign-in.'
                : 'Two-factor authentication is managed by your identity provider.'
          }>
          {!isSharedAccount && (
            <div>
              <ProfileMfaCommand canUseLocalPassword={canUseLocalPasswordMfa} />
            </div>
          )}
        </OverviewRow>
        <SessionsCommand formatDate={formatDate} shared={isSharedAccount} />
      </OverviewCard>
    </>
  );
}

function EditDisplayName({ current }: { current: string }) {
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState(current);
  const [saved, setSaved] = useSaveConfirmation();
  const update = useMutate('updateCurrentProfile', {
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ['getCurrentProfile'] });
      setOpen(false);
      setSaved(true);
    },
  });
  const displayName = name.trim();
  const valid = displayName.length <= 100 && new RegExp(Constants.validNameIdentifier).test(displayName);
  const canSave = valid && displayName !== current && !update.isPending;
  const handleOpen = (next: boolean) => {
    if (update.isPending) return;
    update.reset();
    setSaved(false);
    setName(current);
    setOpen(next);
  };
  return (
    <Dialog open={open} onOpenChange={handleOpen}>
      <div className="flex items-center gap-2">
        <DialogTrigger asChild>
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label="Edit display name"
            title="Edit display name"
            className="text-muted-foreground">
            <Pencil />
          </Button>
        </DialogTrigger>
        <SaveCheck saved={saved} label="Display name" />
      </div>
      <DialogContent>
        <DialogHeader>
          <DialogTitle icon={Pencil}>Edit display name</DialogTitle>
          <DialogDescription>
            Choose a unique name with up to 100 letters, numbers, hyphens, or underscores.
          </DialogDescription>
        </DialogHeader>
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            if (canSave) update.mutate({ data: { displayName } });
          }}>
          <div className="grid grid-cols-1 gap-2">
            <label htmlFor="profile-display-name" className="text-sm">
              Display name
            </label>
            <Input
              id="profile-display-name"
              value={name}
              onChange={(event) => {
                if (update.isError) update.reset();
                setName(event.target.value);
              }}
              disabled={update.isPending}
              aria-invalid={!valid || update.isError}
              aria-describedby={!valid || update.isError ? 'profile-name-error' : undefined}
            />
            {(!valid || update.isError) && (
              <p id="profile-name-error" role="alert" className="text-sm text-destructive">
                {!valid
                  ? 'Enter a valid display name.'
                  : (update.validationErrors ?? 'Could not save your display name.')}
              </p>
            )}
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" disabled={update.isPending} onClick={() => handleOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={!canSave}>
              Save
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Preferences({ preferences }: { preferences?: UserPreferencesView }) {
  const queryClient = useQueryClient();
  const [zoneSaved, setZoneSaved] = useSaveConfirmation();
  const [clockSaved, setClockSaved] = useSaveConfirmation();
  const [dateSaved, setDateSaved] = useSaveConfirmation();
  const patch = useMutate('patchProfilePreferences', {
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['getProfilePreferences'] }),
  });
  function save(data: PatchUserPreferencesRequest, setSaved: (saved: boolean) => void) {
    setSaved(false);
    patch.mutate({ data }, { onSuccess: () => setSaved(true) });
  }
  const pending = patch.isPending ? patch.variables.data : undefined;
  // The first preferences write otherwise initializes the time zone to UTC.
  const timeZone = preferences?.timeZone ?? getBrowserTimezone();
  const initialZone = preferences?.timeZone == null ? { timeZone } : {};
  return (
    <OverviewCard title="Preferences">
      <OverviewRow label="Time zone" saved={zoneSaved}>
        <TimezoneSelectField
          value={pending?.timeZone ?? timeZone}
          onChange={(timeZone) => save({ timeZone }, setZoneSaved)}
          disabled={patch.isPending}
          className="max-w-full @md:max-w-80"
        />
      </OverviewRow>
      <OverviewRow label="Clock format" saved={clockSaved}>
        <FieldSegmentedControl
          aria-label="Clock format"
          value={pending?.dateTimeFormat ?? preferences?.dateTimeFormat ?? UserDateTimeFormat.System}
          options={DATE_TIME_FORMAT_OPTIONS}
          disabled={patch.isPending}
          onChange={(dateTimeFormat) => save({ ...initialZone, dateTimeFormat }, setClockSaved)}
        />
      </OverviewRow>
      <OverviewRow label="Date display" saved={dateSaved} description="Show “2 days ago” or the full date and time.">
        <FieldSegmentedControl
          aria-label="Date display"
          value={pending?.dateDisplay ?? preferences?.dateDisplay ?? UserDateDisplay.Relative}
          options={DATE_DISPLAY_OPTIONS}
          disabled={patch.isPending}
          onChange={(dateDisplay) => save({ ...initialZone, dateDisplay }, setDateSaved)}
        />
      </OverviewRow>
      {patch.isError && (
        <p role="alert" className="py-2 text-sm text-destructive">
          Could not save this preference. Try again.
        </p>
      )}
      <AppearanceRow />
    </OverviewCard>
  );
}

function PasswordCommand() {
  const { passwordMinimumLength, passwordMaximumLength } = useSetupContext();
  const queryClient = useQueryClient();
  const changePassword = useMutate('changeCurrentPassword');
  const [open, setOpen] = useState(false);
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');

  const validationError = useMemo(() => {
    if (!newPassword || !confirmPassword) return undefined;
    const length = [...newPassword].length;
    if (length < passwordMinimumLength) return `New password must be at least ${passwordMinimumLength} characters.`;
    if (length > passwordMaximumLength) return `New password must be no more than ${passwordMaximumLength} characters.`;
    return newPassword === confirmPassword ? undefined : 'New password and confirmation do not match.';
  }, [newPassword, confirmPassword, passwordMinimumLength, passwordMaximumLength]);

  const canSubmit = Boolean(currentPassword && newPassword && confirmPassword && !validationError);

  const handleOpenChange = (nextOpen: boolean) => {
    if (changePassword.isPending) return;
    setOpen(nextOpen);
    setCurrentPassword('');
    setNewPassword('');
    setConfirmPassword('');
    changePassword.reset();
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (!canSubmit || changePassword.isPending) return;

    try {
      await changePassword.mutateAsync({
        data: {
          currentPassword,
          newPassword,
        },
      });
    } catch {
      // Keep the dialog open; shared HTTP handling and inline validation report the error.
      return;
    }

    setCurrentPassword('');
    setNewPassword('');
    setConfirmPassword('');
    setOpen(false);
    await queryClient.invalidateQueries({ queryKey: ['listProfileSessions'] });
    toast.success('Password changed.');
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogTrigger asChild>
        <Button type="button" variant="outline" size="sm">
          <KeyRound className="size-4" />
          Change Password
        </Button>
      </DialogTrigger>
      <DialogContent>
        <DialogHeader>
          <DialogTitle icon={KeyRound}>Change password</DialogTitle>
          <DialogDescription>Changing your password signs out other Citadel sessions.</DialogDescription>
        </DialogHeader>
        <form className="grid gap-3" onSubmit={handleSubmit}>
          <div className="grid grid-cols-1 gap-2">
            <label htmlFor="profile-current-password" className="text-sm">
              Current password
            </label>
            <Input
              id="profile-current-password"
              type="password"
              value={currentPassword}
              autoComplete="current-password"
              disabled={changePassword.isPending}
              onChange={(event) => setCurrentPassword(event.target.value)}
            />
          </div>
          <div className="grid grid-cols-1 gap-2">
            <label htmlFor="profile-new-password" className="text-sm">
              New password
            </label>
            <Input
              id="profile-new-password"
              aria-describedby="profile-password-feedback"
              type="password"
              value={newPassword}
              autoComplete="new-password"
              disabled={changePassword.isPending}
              onChange={(event) => setNewPassword(event.target.value)}
            />
            <PasswordFeedback
              id="profile-password-feedback"
              password={newPassword}
              minimumLength={passwordMinimumLength}
              maximumLength={passwordMaximumLength}
            />
          </div>
          <div className="grid grid-cols-1 gap-2">
            <label htmlFor="profile-confirm-password" className="text-sm">
              Confirm new password
            </label>
            <Input
              id="profile-confirm-password"
              type="password"
              value={confirmPassword}
              autoComplete="new-password"
              disabled={changePassword.isPending}
              onChange={(event) => setConfirmPassword(event.target.value)}
            />
          </div>
          {(validationError || changePassword.validationErrors) && (
            <p className="text-sm text-destructive">{validationError ?? changePassword.validationErrors}</p>
          )}

          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={changePassword.isPending}
              onClick={() => handleOpenChange(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={!canSubmit || changePassword.isPending}>
              Change Password
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function SessionsCommand({ formatDate, shared }: { formatDate: ProfileDateFormatter; shared: boolean }) {
  const [open, setOpen] = useState(false);
  const queryClient = useQueryClient();
  const sessionsQuery = useRead('listProfileSessions', undefined, { staleTime: Infinity });
  const sessions = sessionsQuery.data?.data;
  const revokeSession = useMutate('revokeProfileSession');
  const revokeOtherSessions = useMutate('revokeOtherProfileSessions');
  const [confirmAction, setConfirmAction] = useState<ConfirmSessionAction | null>(null);

  const handleConfirm = async () => {
    if (!confirmAction) return;

    if (confirmAction.type === 'session') {
      await revokeSession.mutateAsync({ sessionId: confirmAction.session.id });
      toast.success('Session revoked.');
    } else {
      const response = await revokeOtherSessions.mutateAsync({});
      toast.success(`${response.data.count} session${Number(response.data.count) === 1 ? '' : 's'} revoked.`);
    }

    setConfirmAction(null);
    await queryClient.invalidateQueries({ queryKey: ['listProfileSessions'] });
  };

  return (
    <Collapsible open={open} onOpenChange={setOpen}>
      <OverviewRow
        label={<>Active sessions {sessions && <Badge variant="secondary">{sessions.sessions.length}</Badge>}</>}
        description={
          shared
            ? 'Only this browser session is visible for shared accounts.'
            : 'Review devices signed in to your account.'
        }>
        <div>
          <CollapsibleTrigger asChild>
            <Button
              variant="outline"
              size="sm"
              aria-label={
                sessions
                  ? `Manage active sessions: ${sessions.sessions.length} session${sessions.sessions.length === 1 ? '' : 's'}`
                  : 'Manage active sessions'
              }>
              <Laptop /> Manage active sessions{' '}
              <ChevronDown className={`motion-safe:transition-transform ${open ? 'rotate-180' : ''}`} />
            </Button>
          </CollapsibleTrigger>
        </div>
      </OverviewRow>
      <CollapsibleContent className="mb-(--surface-padding) overflow-hidden rounded-lg border">
        <div className="flex flex-wrap items-center justify-end gap-2 border-b bg-muted/30 p-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={sessionsQuery.isFetching}
            onClick={() => void sessionsQuery.refetch()}>
            <RefreshCw className={sessionsQuery.isFetching ? 'motion-safe:animate-spin' : ''} /> Refresh
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={
              shared ||
              !sessions?.canRevokeOtherSessions ||
              sessions.sessions.length <= 1 ||
              revokeOtherSessions.isPending
            }
            onClick={() => setConfirmAction({ type: 'other-sessions' })}>
            Sign Out Others
          </Button>
        </div>
        {sessionsQuery.isLoading ? (
          <div className="p-3">
            <Skeleton className="h-24 w-full" />
          </div>
        ) : sessionsQuery.isError && !sessions ? (
          <ResourceReadError
            error={sessionsQuery.error}
            refetch={sessionsQuery.refetch}
            isFetching={sessionsQuery.isFetching}
          />
        ) : sessions?.sessions.length ? (
          <div className="divide-y">
            {sessions.sessions.map((session) => (
              <SessionRow
                key={session.id}
                session={session}
                formatDate={formatDate}
                disabled={shared || revokeSession.isPending}
                onRevoke={() => setConfirmAction({ type: 'session', session })}
              />
            ))}
          </div>
        ) : (
          <p className="p-3 text-sm text-muted-foreground">No active sessions found.</p>
        )}
      </CollapsibleContent>

      <ConfirmSessionDialog
        action={confirmAction}
        pending={revokeSession.isPending || revokeOtherSessions.isPending}
        onOpenChange={(open) => !open && setConfirmAction(null)}
        onConfirm={handleConfirm}
      />
    </Collapsible>
  );
}

function SessionRow({
  session,
  formatDate,
  disabled,
  onRevoke,
}: {
  session: UserSessionSummaryView;
  formatDate: ProfileDateFormatter;
  disabled: boolean;
  onRevoke: () => void;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-3 p-3 @3xl:flex-row @3xl:items-center">
      <div className="flex min-w-0 flex-1 items-center gap-2">
        <Laptop aria-hidden className="size-4 shrink-0 text-muted-foreground" />
        <span className="min-w-0 text-sm font-medium wrap-anywhere">{session.displayName}</span>
        {session.isCurrent && <Badge variant="secondary">Current</Badge>}
      </div>
      <dl className="grid min-w-0 flex-[2] gap-3 text-sm @lg:grid-cols-3">
        <div>
          <dt className="text-xs text-muted-foreground">IP address</dt>
          <dd className="wrap-anywhere">{session.ipAddress ?? 'Unknown'}</dd>
        </div>
        <div>
          <dt className="text-xs text-muted-foreground">Last seen</dt>
          <dd>
            <Timestamp
              value={session.lastSeenAt}
              formatDateTime={formatDate}
              className="max-w-full whitespace-normal"
            />
          </dd>
        </div>
        <div>
          <dt className="text-xs text-muted-foreground">Expires</dt>
          <dd>{formatDate(session.expiresAt, 'exact')}</dd>
        </div>
      </dl>
      <Button type="button" variant="outline" size="sm" disabled={session.isCurrent || disabled} onClick={onRevoke}>
        Revoke
      </Button>
    </div>
  );
}

function ConfirmSessionDialog({
  action,
  pending,
  onOpenChange,
  onConfirm,
}: {
  action: ConfirmSessionAction | null;
  pending: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
}) {
  const title = action?.type === 'session' ? 'Revoke Session' : 'Sign Out Other Sessions';
  const description =
    action?.type === 'session'
      ? `Revoke "${action.session.displayName}" from your account.`
      : 'Revoke every other active Citadel session for your account.';

  return (
    <Dialog open={Boolean(action)} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle icon={Laptop}>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={pending}>
            Cancel
          </Button>
          <Button onClick={onConfirm} disabled={pending}>
            Confirm
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
