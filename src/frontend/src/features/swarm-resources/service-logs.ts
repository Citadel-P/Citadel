import type { LogEntry } from '@/components/custom/log-viewer';
import { getTaskName } from '@/lib/utils';

const DOCKER_LOG_TIMESTAMP = /^(\d{4}-\d{2}-\d{2}T\S+)\s+(.*)$/s;
const DOCKER_SERVICE_SOURCE = /^(\S+)@\S+\s+\|\s?(.*)$/s;
const DOCKER_SWARM_TASK_DETAIL = /(?:^|,)com\.docker\.swarm\.task\.id=([^,\s]+)/;

export type ServiceLogEntry = LogEntry & { labelled?: boolean };

export const parseServiceLogs = (
  lines: string[],
  tasks: { id: string; name?: string | null; serviceName?: string | null; slot?: number | string | null }[],
  labelTasks = true,
): ServiceLogEntry[] => {
  const taskNamesById = new Map(tasks.map((task) => [task.id, getTaskName(task)]));
  const taskNames = [...taskNamesById.values()];
  const entries: ServiceLogEntry[] = [];

  for (const chunk of lines) {
    for (const line of chunk.split(/\r?\n/)) {
      if (!line) continue;

      const timestampMatch = line.match(DOCKER_LOG_TIMESTAMP);
      const timestamp = timestampMatch?.[1];
      let message = timestampMatch?.[2] ?? line;
      const detailsEnd = message.indexOf(' ');
      const detailMatch = detailsEnd > 0 ? message.slice(0, detailsEnd).match(DOCKER_SWARM_TASK_DETAIL) : null;
      const detailTaskId = detailMatch?.[1];
      if (detailTaskId) {
        const taskLabel = taskNamesById.get(detailTaskId) ?? detailTaskId.slice(0, 12);
        const text = message.slice(detailsEnd + 1);
        message = labelTasks ? `[${taskLabel}] ${text}` : text;
      } else {
        const sourceMatch = message.match(DOCKER_SERVICE_SOURCE);
        if (!sourceMatch) {
          entries.push({ timestamp, message });
          continue;
        }
        const source = sourceMatch[1];
        const taskName = taskNames.find((name) => source === name || source.startsWith(`${name}.`));
        if (!taskName) {
          entries.push({ timestamp, message });
          continue;
        }
        message = labelTasks ? `[${taskName}] ${sourceMatch[2]}` : sourceMatch[2];
      }

      entries.push({ timestamp, message, labelled: labelTasks });
    }
  }

  return entries;
};
