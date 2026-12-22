import { type ReactNode, useContext } from 'react';
import type { CurrentProfileView, ProfileResourceInfo } from '@/api/generated/api.types';
import { AppearanceCustomizer } from '@/components/custom/appearance-customizer';
import { OverviewCard, OverviewRow } from '@/components/custom/overview-card';
import { Timestamp } from '@/components/custom/timestamp';
import { Badge } from '@/components/ui/badge';
import { AppearanceContext } from '@/lib/appearance/appearance-context';
import { FONT_OPTIONS } from '@/lib/appearance/appearance-config';
import { getInitials, type ProfileDateFormatter } from './utils';

function Memberships({ label, items }: { label: string; items: ProfileResourceInfo[] }) {
  return (
    <div className="min-w-0 space-y-2">
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="flex flex-wrap gap-1.5 text-sm">
        {items.length
          ? items.map((item) => (
              <Badge
                key={item.id}
                variant="secondary"
                className="max-w-full whitespace-normal wrap-anywhere font-normal">
                {item.name}
              </Badge>
            ))
          : 'None'}
      </dd>
    </div>
  );
}

export function AccountCard({
  profile,
  formatDate,
  children,
}: {
  profile: CurrentProfileView;
  formatDate: ProfileDateFormatter;
  children: ReactNode;
}) {
  return (
    <OverviewCard title="Account">
      <div className="flex items-center gap-3 py-(--surface-padding)">
        <span
          aria-hidden
          className="flex size-11 shrink-0 items-center justify-center rounded-lg border border-primary/15 bg-primary/5 text-sm font-medium text-primary dark:text-foreground">
          {getInitials(profile.displayName)}
        </span>
        <div className="min-w-0 flex-1">
          {children}
          <div className="mt-0.5 text-sm text-muted-foreground wrap-anywhere">{profile.email}</div>
        </div>
      </div>
      <dl className="grid gap-4 py-(--surface-padding) @xs:grid-cols-2">
        <div className="min-w-0 space-y-1">
          <dt className="text-xs text-muted-foreground">Sign-in method</dt>
          <dd className="text-sm wrap-anywhere">{profile.authentication.label}</dd>
        </div>
        <div className="min-w-0 space-y-1">
          <dt className="text-xs text-muted-foreground">Account created</dt>
          <dd>
            <Timestamp value={profile.createdAt} formatDateTime={formatDate} className="max-w-full whitespace-normal" />
          </dd>
        </div>
      </dl>
      <dl className="grid gap-4 py-(--surface-padding) @xs:grid-cols-2">
        <Memberships label="Direct roles" items={profile.directRoles} />
        <Memberships label="Teams" items={profile.teams} />
      </dl>
    </OverviewCard>
  );
}

export function AppearanceRow() {
  const appearance = useContext(AppearanceContext);
  const prefs = appearance?.preferences;
  return (
    <OverviewRow
      label="Appearance"
      saved={Boolean(appearance?.savedField)}
      description={
        prefs && (
          <>
            {prefs.mode} mode · {prefs.contentLayout} layout · {prefs.density} density
            <br />
            {prefs.color} accent · {FONT_OPTIONS.find((font) => font.value === prefs.font)?.label} ·{' '}
            {prefs.radius === 'None' ? 'Square corners' : `${prefs.radius} radius`}
          </>
        )
      }>
      <div>
        <AppearanceCustomizer showLabel />
      </div>
    </OverviewRow>
  );
}
