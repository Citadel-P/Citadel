import { useEffect, useEffectEvent, useMemo, useState } from 'react';
import type { AuthorizedScript, ScriptContract, ScriptAnalysis } from '@/api/generated/api.types';
import { ownsErrorFeedback } from '@/lib/action-feedback';
import { useMutate } from '@/lib/hooks';
import { requestErrorMessage, requestErrorStatus } from '@/lib/request-error';
import { parameterError, toContract, type Parameter } from '../contract';

export type Detection = {
  analysis?: ScriptAnalysis | null;
  outputs?: ScriptContract['outputs'];
  issue?: string;
  hint?: string;
  pending?: boolean;
};

export function useDetectedOutputs(
  code: string,
  inputs: Parameter[],
  resource: AuthorizedScript | undefined,
  inputsChanged: boolean,
  disabled?: boolean,
): Detection {
  const { savePrivate } = useMutate('previewScriptOutputs', ownsErrorFeedback);
  const saved = code === resource?.code && (!inputsChanged || !code.includes('setOutput'));
  // Only output inference consumes the configured types. A missing type
  // must not prevent a later code edit from providing the missing hint.
  const outputInputs = code.includes('setOutput') ? inputs : undefined;
  const draft = useMemo(() => {
    if (disabled || saved || (!outputInputs && !code.includes('args'))) return;
    const valid = outputInputs?.filter((row) => !parameterError([row])) ?? [];
    return { scriptId: resource?.id, code, contract: toContract({ inputs: valid }) };
  }, [code, outputInputs, resource?.id, saved, disabled]);
  const [result, setResult] = useState<{ draft: typeof draft; detection: Detection }>();
  const check = useEffectEvent(async (data: NonNullable<typeof draft>, signal: AbortSignal) => {
    try {
      const response = await savePrivate({ data, params: { signal } });
      if (!signal.aborted) {
        const { outputs, analysis } = response.data;
        setResult({
          draft: data,
          detection: {
            outputs,
            analysis,
            issue: data.code.includes('setOutput') ? (analysis?.issue ?? undefined) : undefined,
          },
        });
      }
    } catch (error) {
      if (signal.aborted) return;
      const detection =
        requestErrorStatus(error) === 400
          ? { issue: requestErrorMessage(error) }
          : { hint: 'Preview unavailable. Saving will check the Script again.' };
      setResult({ draft: data, detection });
    }
  });
  useEffect(() => {
    if (!draft) return;
    const controller = new AbortController();
    const timer = window.setTimeout(() => void check(draft, controller.signal), 550);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [draft]);

  const outputs = resource?.contract?.outputs;
  return useMemo(() => {
    if (saved || disabled) return { outputs, analysis: resource?.analysis };
    if (draft && result?.draft === draft) return result.detection;
    // The positions stay valid when only input types change.
    const analysis =
      code === resource?.code
        ? resource.analysis
        : result?.draft?.code === code
          ? result.detection.analysis
          : undefined;
    return {
      analysis,
      outputs: code.includes('setOutput') ? undefined : {},
      hint: draft ? 'Checking references…' : undefined,
      pending: !!draft,
    };
  }, [code, disabled, draft, outputs, result, saved, resource?.analysis, resource?.code]);
}
