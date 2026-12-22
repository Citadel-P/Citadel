import { useContext } from 'react';
import { AppContent } from '@/components/custom/app-content';
import { PageHeader } from '@/components/custom/page-header';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { PreferencesUserContext } from '@/lib/appearance/appearance-context';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { ResourceSkeleton } from '@/pages/resource-skeleton';
import { ProfileForm } from './profile-form';

export default function ProfilePage() {
  const profileQuery = useRead('getCurrentProfile');
  const cacheRevision = useContext(PreferencesUserContext);
  const preferencesQuery = useRead('getProfilePreferences', undefined, { cacheRevision });
  const formatDate = useProfileDateTimeFormatter();
  const profile = profileQuery.data?.data;

  if (profileQuery.isLoading || preferencesQuery.isLoading) return <ResourceSkeleton variant="profile" />;

  return (
    <AppContent className="space-y-(--section-gap)">
      <PageHeader
        title="My profile"
        icon={<CitadelIcons.User />}
        description="Review your access, customize Citadel, and manage sign-in security."
      />
      {profile ? (
        <ProfileForm
          key={profile.id}
          profile={profile}
          preferences={preferencesQuery.data?.data}
          preferencesError={preferencesQuery.isError ? preferencesQuery : undefined}
          formatDate={formatDate}
        />
      ) : (
        <ResourceReadError
          error={profileQuery.error}
          refetch={profileQuery.refetch}
          isFetching={profileQuery.isFetching}
        />
      )}
    </AppContent>
  );
}
