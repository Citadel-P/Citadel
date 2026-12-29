import { FileText, GitBranch, History } from 'lucide-react';
import {
  HealthAttention,
  PlatformType,
  StackReleaseStatus,
  StackSource,
  type StackView,
} from '@/api/generated/api.types';
import { WorkloadSummary, useWorkloadSnapshotTime } from '@/components/custom/workload-summary';
import { CitadelIcons } from '@/lib/icons';

function stackSource(stack: StackView) {
  if (stack.stackSource === StackSource.Host) return 'Host files';
  if (stack.stackSource === StackSource.WebEditor) return 'Web Editor';
  const git = stack.spec?.$type === 'Git' ? stack.spec : undefined;
  const branch = stack.catalogGit?.branch || git?.branch || stack.source?.branch;
  const commit = git ? git.commitSha : stack.source?.requestedCommitSha;
  const ref = commit?.slice(0, 8) || branch;
  return ref ? `Git · ${ref}` : 'Git';
}

// The health snapshot contains containers or tasks, which may be replicas of the same service.
function runningMembers({ probeHealth, platformId, status, stackSource }: StackView) {
  const { members, membersTruncated, expected } = probeHealth;
  if (
    (status === StackReleaseStatus.Created && stackSource !== StackSource.Host) ||
    probeHealth.attention.includes(HealthAttention.ObservationStale) ||
    membersTruncated ||
    (!members.length && expected !== 0) ||
    members.some((member) => !member.available || member.platformId !== platformId)
  )
    return null;
  const running = members.filter((member) => member.state.toLowerCase() === 'running').length;
  return expected == null || probeHealth.counts.completed || running > expected
    ? `${running} running`
    : `${running}/${expected} running`;
}

export function StackSummary({ resource }: { resource: StackView }) {
  const now = useWorkloadSnapshotTime(resource);
  const source = stackSource(resource);
  const swarm = resource.platformType === PlatformType.DockerSwarm;
  return (
    <WorkloadSummary
      resource={resource}
      label="Stack details"
      deployed={resource.status !== StackReleaseStatus.Created}
      live={now !== null && resource.status !== StackReleaseStatus.Stopped}
      metrics={[
        {
          icon: resource.stackSource === StackSource.Git ? GitBranch : FileText,
          label: 'Configuration source',
          value: (
            <span className="block truncate" title={source}>
              {source}
            </span>
          ),
        },
        {
          icon: swarm ? CitadelIcons.Task : CitadelIcons.Container,
          label: swarm ? 'Tasks' : 'Containers',
          value: now === null ? null : runningMembers(resource),
        },
        {
          icon: History,
          label: 'Release version',
          value: resource.imported
            ? 'Imported'
            : resource.hasApplied === false || resource.status === StackReleaseStatus.Created
              ? resource.stackSource === StackSource.Host
                ? 'Linked'
                : 'Draft'
              : resource.version
                ? `v${resource.version}`
                : null,
        },
      ]}
    />
  );
}
