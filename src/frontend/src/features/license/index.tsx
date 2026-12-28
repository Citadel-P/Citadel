import { useQueryClient } from '@tanstack/react-query';
import { AlertTriangle, Check, ChevronDown, Lock } from 'lucide-react';
import type { ReactNode } from 'react';
import { LicenseStatus, type LicenseView } from '@/api/generated/api.types';
import { CitadelLogo } from '@/components/custom/citadel-logo';
import { AppContent } from '@/components/custom/app-content';
import { CopyToClipboard } from '@/components/custom/copy-to-clipboard';
import { OverviewCard, OverviewRow } from '@/components/custom/overview-card';
import { PageHeader } from '@/components/custom/page-header';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { StateBadge } from '@/components/custom/state-badge';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { ResourceSkeleton } from '@/pages/resource-skeleton';
import { LICENSE_CAPABILITY_DESCRIPTIONS, LICENSE_CAPABILITY_LABELS, LICENSE_STATUS_LABELS } from './license-labels';
import { LicenseManagement } from './management';

export default function LicensePage() {
  const queryClient = useQueryClient();
  const licenseQuery = useRead('getLicense');
  const requestQuery = useRead('getLicenseRequest');
  const license = licenseQuery.data?.data;

  const refresh = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ['getLicense'] }),
      queryClient.invalidateQueries({ queryKey: ['getLicenseEntitlements'] }),
      queryClient.invalidateQueries({ queryKey: ['getLicenseRequest'] }),
    ]);
  };

  if (licenseQuery.isLoading) return <ResourceSkeleton variant="license" />;

  return (
    <AppContent className="space-y-(--section-gap)">
      <PageHeader
        title="License"
        description="Check which features are available and manage this instance’s offline license."
        icon={<CitadelIcons.License />}
      />
      {licenseQuery.isError || !license ? (
        <ResourceReadError
          error={licenseQuery.error}
          refetch={licenseQuery.refetch}
          isFetching={licenseQuery.isFetching}
        />
      ) : (
        <>
          {license.warnings.length > 0 && (
            <Alert className="border-status-warning-border bg-status-warning-subtle text-status-warning-foreground">
              <AlertTriangle />
              <AlertTitle>License needs attention</AlertTitle>
              <AlertDescription className="text-inherit">
                {license.warnings.map((warning, index) => (
                  <p key={index}>{warning}</p>
                ))}
              </AlertDescription>
            </Alert>
          )}
          <div className="grid min-w-0 gap-(--section-gap) xl:grid-cols-2">
            <Edition
              license={license}
              coreVersion={requestQuery.isError ? undefined : requestQuery.data?.data.coreVersion}
            />
            <LicenseManagement license={license} requestQuery={requestQuery} refresh={refresh} />
          </div>
          <Capabilities license={license} />
        </>
      )}
    </AppContent>
  );
}

function Fact({ label, children, full }: { label: string; children: ReactNode; full?: boolean }) {
  if (children == null) return null;
  return (
    <div className={full ? 'col-span-full min-w-0 space-y-1' : 'min-w-0 space-y-1'}>
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="text-sm wrap-anywhere">{children}</dd>
    </div>
  );
}

function Edition({ license, coreVersion }: { license: LicenseView; coreVersion?: string }) {
  const formatDate = useProfileDateTimeFormatter();
  const date = (value: string | null) => value && formatDate(value, 'exact');
  const community = license.status === LicenseStatus.Community;
  const fallback = license.licensedEdition && license.licensedEdition !== license.effectiveEdition;
  const expired = license.status === LicenseStatus.Expired;
  const status = !community && (
    <StateBadge kind="license" value={license.status} label={LICENSE_STATUS_LABELS[license.status]} />
  );
  return (
    <OverviewCard title="Current edition">
      <div className="flex items-center gap-3 py-(--surface-padding)">
        <CitadelLogo className="size-10 shrink-0" />
        <div className="min-w-0 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="text-sm font-medium wrap-anywhere">Citadel {license.effectiveEdition}</h3>
            {!fallback && status}
          </div>
          <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground wrap-anywhere">
            {fallback && (
              <>
                {license.licensedEdition} license {status}
              </>
            )}
            {community ? 'No paid license installed.' : license.customerName}
          </div>
        </div>
      </div>
      <dl className="grid gap-4 py-(--surface-padding) @lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <Fact label="Instance ID">
          <CopyToClipboard textToCopy={license.instanceId} textClassName="whitespace-normal wrap-anywhere" />
        </Fact>
        <Fact label="Core version">{coreVersion}</Fact>
        {license.status === LicenseStatus.NotYetValid && <Fact label="Valid from">{date(license.notBefore)}</Fact>}
        <Fact label={expired || license.status === LicenseStatus.GracePeriod ? 'Expired on' : 'Expires'}>
          {date(license.expiresAt)}
        </Fact>
        <Fact label={expired ? 'Grace period ended' : 'Grace period ends'}>{date(license.graceUntil)}</Fact>
      </dl>
      {!community && (
        <details className="group py-3">
          <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 text-sm">
            License details{' '}
            <ChevronDown className="size-3.5 text-muted-foreground motion-safe:transition-transform group-open:rotate-180" />
          </summary>
          <dl className="mt-4 grid gap-4 @lg:grid-cols-2">
            <Fact label="License ID">{license.licenseId}</Fact>
            <Fact label="Customer ID">{license.customerId}</Fact>
            <Fact label="Issued">{date(license.issuedAt)}</Fact>
            {license.status !== LicenseStatus.NotYetValid && <Fact label="Valid from">{date(license.notBefore)}</Fact>}
            <Fact label="Schema">{license.licenseSchema}</Fact>
            <Fact label="Replaces">{license.replacedLicenseId}</Fact>
            {license.fingerprint && (
              <Fact label="Fingerprint" full>
                <CopyToClipboard
                  textToCopy={license.fingerprint}
                  textClassName="whitespace-normal wrap-anywhere font-mono text-xs"
                />
              </Fact>
            )}
          </dl>
        </details>
      )}
    </OverviewCard>
  );
}

function Capabilities({ license }: { license: LicenseView }) {
  const included = license.capabilities.filter((item) => item.enabled).length;
  return (
    <OverviewCard title="Advanced capabilities" summary={`${included} of ${license.capabilities.length} included`}>
      {license.capabilities.map(({ capability, enabled }) => (
        <OverviewRow
          key={capability}
          label={LICENSE_CAPABILITY_LABELS[capability] ?? capability}
          description={LICENSE_CAPABILITY_DESCRIPTIONS[capability]}>
          {enabled ? (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-xs text-status-success-foreground">
              <Check aria-hidden className="size-3.5 text-status-success" /> Included
            </span>
          ) : (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
              <Lock aria-hidden className="size-3.5" /> Not included
            </span>
          )}
        </OverviewRow>
      ))}
    </OverviewCard>
  );
}
