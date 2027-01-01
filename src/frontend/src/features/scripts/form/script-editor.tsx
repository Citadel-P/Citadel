import { useEffect, useMemo, useState } from 'react';
import { CircleHelp, FileCode, TriangleAlert } from 'lucide-react';
import type { editor as Monaco } from 'monaco-editor';
import type { ScriptReference } from '@/api/generated/api.types';
import { ReferenceSection, ReferenceLines, ReferenceName } from '@/components/custom/file-binding-review';
import { FileEditorPane, FileEditorToolbar, downloadText } from '@/components/custom/workload-file-editor';
import { AlertMessage } from '@/components/custom/alert-message';
import { Badge } from '@/components/ui/badge';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { bindingEditorClass, goToReference, highlightReferences } from '@/lib/file-bindings';
import { useScriptEditor, MonacoEditor } from '@/lib/monaco';
import { typeLabel } from '@/lib/parameters';
import { parameterError } from '../contract';
import type { Detection } from '../hooks/useDetectedOutputs';
import { Parameters, type InputSettings } from './parameters';

function locations(references: ScriptReference[] | undefined, output: boolean) {
  const groups = new Map<string, number[]>();
  for (const ref of references ?? []) {
    if (ref.output !== output) continue;
    const lines = groups.get(ref.name) ?? [];
    lines.push(ref.line);
    groups.set(ref.name, lines);
  }
  return groups;
}

type Props = InputSettings & {
  code: string;
  inputSession: string;
  onCode: (value: string) => void;
  detected: Detection;
  saved?: Record<string, string>;
};

export function ScriptEditor({ code, inputSession, onCode, detected, saved, ...settings }: Props) {
  const [expanded, setExpanded] = useState(false);
  const [editor, setEditor] = useState<Monaco.IStandaloneCodeEditor>();
  const { inputs, disabled } = settings;
  const { analysis, outputs, hint, issue } = detected;
  const refs = analysis?.references;
  const inputLines = useMemo(() => locations(refs, false), [refs]);
  const outputLines = useMemo(() => locations(refs, true), [refs]);
  const names = [...new Set([...outputLines.keys(), ...Object.keys(outputs ?? {})])];
  const changes =
    code.trim() && !issue && !analysis?.issue && outputs
      ? Object.entries(saved ?? {}).filter(([key, type]) => outputs[key] !== type)
      : [];
  const diagnostic = issue?.match(/^Line (\d+) · (.+)$/);
  const line = Number(diagnostic?.[1]);
  const message = diagnostic?.[2] ?? issue;
  const configure = useScriptEditor(inputs.filter((row) => !parameterError([row])));
  const goTo = (line: number) => goToReference(editor, line);
  useEffect(() => {
    if (!editor || !refs?.length) return;
    return highlightReferences(editor, refs, ({ name, line, column, output }) => {
      const type = output ? outputs?.[name] : inputs.find((input) => input.name === name)?.type;
      return {
        lineNumber: line,
        startColumn: column,
        endColumn: column + name.length,
        inlineClassName: type ? 'file-variable' : 'file-env',
        message: [output ? 'Script output' : 'Script input', name, typeLabel(type)].filter(Boolean).join(' · '),
      };
    });
  }, [editor, refs, inputs, outputs]);

  return (
    <div className="min-w-0 overflow-hidden rounded-md border">
      <FileEditorToolbar
        expanded={expanded}
        toggle={() => setExpanded((value) => !value)}
        download={() => downloadText('script.mts', code)}>
        <FileCode className="size-3.5 text-muted-foreground" />
        <span className="font-medium">script.mts</span>
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              className="text-muted-foreground hover:text-foreground"
              aria-label="About Script inputs and outputs">
              <CircleHelp className="size-3.5" />
            </button>
          </TooltipTrigger>
          <TooltipContent className="max-w-xs">
            Read inputs with <code>args.name</code>. Use <code>{'run.setOutput("name", value)'}</code> to share a result
            with later workflow steps. Only share public values.
          </TooltipContent>
        </Tooltip>
        {hint && <span className="text-muted-foreground">{hint}</span>}
      </FileEditorToolbar>
      <FileEditorPane expanded={expanded}>
        <MonacoEditor
          className={bindingEditorClass}
          value={code}
          language="typescript"
          filename="script.mts"
          minHeight={360}
          folding
          minimap
          fillHeight={expanded}
          readOnly={disabled}
          configureMonaco={configure}
          onValueChange={onCode}
          onEditor={setEditor}
          diagnostics={line && message ? [{ lineNumber: line, message }] : []}
        />
      </FileEditorPane>
      {message && (
        <div role="alert">
          <AlertMessage type="error" className="my-0 rounded-none border-x-0 border-b-0 py-2" defaultExpanded>
            <div className="flex flex-wrap items-center gap-2 text-xs text-status-danger-foreground">
              {!!line && <ReferenceLines lines={[line]} goTo={goTo} />} {message}
            </div>
          </AlertMessage>
        </div>
      )}
      {analysis?.truncated && !message && (
        <p className="border-t px-4 py-2 text-xs text-muted-foreground">
          {analysis.issue ?? 'Showing the first 512 references. All outputs are still checked.'}
        </p>
      )}
      <Parameters
        key={inputSession}
        {...settings}
        locations={inputLines}
        hints={analysis?.inferredInputs}
        canInfer={!analysis?.truncated && (!!analysis || (!detected.pending && !code.includes('args')))}
        goTo={goTo}
      />
      <ReferenceSection
        title="Outputs"
        count={names.length}
        key={changes.length ? 'review' : 'outputs'}
        expanded={!!(names.length || changes.length)}
        summary={
          changes.length > 0 && (
            <span className="ml-auto flex items-center gap-1 font-normal text-status-warning-foreground">
              <TriangleAlert className="size-3.5" />
              Review workflow inputs
            </span>
          )
        }>
        {changes.length > 0 && (
          <div role="status" className="space-y-1 border-t bg-status-warning-subtle px-4 py-2">
            {changes.map(([key, before]) => (
              <p key={key} className="wrap-anywhere">
                <code className="font-medium">{key}</code>{' '}
                {outputs?.[key] ? (
                  <>
                    changed from {typeLabel(before)} to {typeLabel(outputs[key])}.
                  </>
                ) : (
                  'was removed.'
                )}
              </p>
            ))}
            <p className="text-muted-foreground">
              Check any steps that use {changes.length === 1 ? 'this output' : 'these outputs'} before the next run.
            </p>
          </div>
        )}
        <div className="max-h-80 divide-y overflow-y-auto border-t">
          {names.map((name) => (
            <div key={name} className="flex flex-wrap items-center gap-2 px-4 py-2">
              <ReferenceName name={name} lines={outputLines.get(name) ?? []} goTo={goTo} />
              <Badge className="ml-auto font-normal" variant="secondary">
                {typeLabel(outputs?.[name]) ?? 'Unknown type'}
              </Badge>
            </div>
          ))}
          {!names.length && !changes.length && !hint && !issue && (
            <p className="px-4 py-2 text-muted-foreground">
              Use <code>{'run.setOutput("name", value)'}</code> to publish a public result.
            </p>
          )}
        </div>
      </ReferenceSection>
    </div>
  );
}
