export type OutputFrame = {
  kind: string;
  id: string;
  stream: string;
  after: number | null;
  sequence: number;
  logs: string;
};

type Tail = {
  stream?: string;
  sequence: number;
  logs: string;
  truncated: boolean;
  generation: number;
  recovering?: boolean;
};

const limit = 16 * 1024;
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { ignoreBOM: true });
export const emptyTail: Tail = { sequence: 0, logs: '', truncated: false, generation: 0 };

// A generation change rejoins only the selected native output group. Ignore
// late deltas while waiting for the new authorized snapshot.
function gap(previous: Tail): Tail {
  if (previous.recovering) return previous;
  return { ...emptyTail, generation: previous.generation + 1, recovering: true };
}

// The stream changes when Core evicts a preview. Both offsets count UTF-8
// bytes, so an overlapping frame can be trimmed without comparing log text.
export function mergeOutput(previous: Tail, frame: OutputFrame): Tail {
  const { stream, sequence, after, logs } = frame;
  if (!stream || !Number.isSafeInteger(sequence) || sequence < 0 || typeof logs !== 'string' || logs.length > limit)
    return gap(previous);
  if (previous.stream === stream && sequence <= previous.sequence) return previous;
  const bytes = encoder.encode(logs);
  if (bytes.length > limit || bytes.length > sequence) return gap(previous);
  const generation = previous.generation;
  if (after === null) return { stream, sequence, logs, truncated: sequence > bytes.length, generation };

  if (stream !== previous.stream || after !== sequence - bytes.length || after > previous.sequence)
    return gap(previous);
  const overlap = previous.sequence - after;
  if ((bytes[overlap] & 0xc0) === 0x80) return gap(previous);
  const joined = previous.logs + (overlap ? decoder.decode(bytes.subarray(overlap)) : logs);
  const combined = encoder.encode(joined);
  if (combined.length <= limit) return { ...previous, sequence, logs: joined };
  let start = combined.length - limit;
  while ((combined[start] & 0xc0) === 0x80) start++;
  return { stream, sequence, logs: decoder.decode(combined.subarray(start)), truncated: true, generation };
}
