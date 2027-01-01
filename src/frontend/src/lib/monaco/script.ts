import { useCallback, useEffect, useState } from 'react';
import { type Monaco } from '@monaco-editor/react';

const API_TYPES_URI = 'file:///node_modules/citadel-api-types/index.ts';
const API_RESOURCES_URI = 'file:///node_modules/citadel-api-resources/index.ts';
const SCRIPT_TYPES_URI = 'file:///citadel/script/globals.d.ts';
const SCRIPT_INPUTS_URI = 'file:///citadel/script/inputs.d.ts';
const MODULE_DETECTION_FORCE = 3;

const scriptTypesSource = `
import type * as ApiTypes from "citadel-api-types";
import type {
  ScriptResourceGroupName as CitadelGeneratedResourceGroupName,
  ScriptResourceName as CitadelGeneratedResourceName,
  scriptResourceGroups as citadelGeneratedResourceGroups
} from "citadel-api-resources";

type JsonPrimitive = string | number | boolean | null;
type JsonValue = JsonPrimitive | JsonObject | JsonValue[];

interface JsonObject {
  [key: string]: JsonValue;
}

type CitadelGeneratedApi = Pick<
  ApiTypes.Api<unknown>["api"],
  Extract<CitadelGeneratedResourceName, keyof ApiTypes.Api<unknown>["api"]>
>;

type CitadelDropRequestParams<TArgs extends readonly unknown[]> = TArgs extends []
  ? []
  : TArgs extends [...infer TRest, infer TLast]
    ? TLast extends ApiTypes.RequestParams | undefined
      ? TRest
      : TArgs
    : TArgs;

type CitadelUnwrapHttpResponse<TResult> = TResult extends ApiTypes.HttpResponse<infer TData, unknown> ? TData : TResult;

type CitadelScriptJsonInput<T> = T extends string
  ? \`\${T}\`
  : T extends number | boolean | null | undefined
    ? T
    : T extends readonly (infer TItem)[]
      ? CitadelScriptJsonInput<TItem>[]
      : T extends object
        ? { [TKey in keyof T]: CitadelScriptJsonInput<T[TKey]> }
        : T;

type CitadelActionArgs<TArgs extends readonly unknown[]> =
  CitadelDropRequestParams<TArgs> extends infer TOperationArgs extends readonly unknown[]
    ? { [TIndex in keyof TOperationArgs]: CitadelScriptJsonInput<TOperationArgs[TIndex]> }
    : never;

type CitadelActionMethod<TName extends keyof CitadelGeneratedApi> = CitadelGeneratedApi[TName] extends (
  ...args: infer TArgs
) => Promise<infer TResult>
  ? (...args: CitadelActionArgs<TArgs>) => Promise<CitadelUnwrapHttpResponse<TResult>>
  : never;

type CitadelGeneratedScriptApi = {
  [TName in keyof CitadelGeneratedApi]: CitadelActionMethod<TName>;
};

type CitadelResourceGroup<TGroup extends CitadelGeneratedResourceGroupName> = {
  [TName in Extract<(typeof citadelGeneratedResourceGroups)[TGroup][number], keyof CitadelGeneratedApi>]: CitadelActionMethod<TName>;
};

type CitadelGeneratedResourceGroups = {
  [TGroup in CitadelGeneratedResourceGroupName]: CitadelResourceGroup<TGroup>;
};

type CitadelDeploymentsClient = CitadelResourceGroup<"deployments"> & {
  apply: CitadelActionMethod<"applyDeployment">;
  applyDeployment: CitadelActionMethod<"applyDeployment">;
};

type CitadelStacksClient = CitadelResourceGroup<"stacks"> & {
  apply: CitadelActionMethod<"applyStack">;
  applyStack: CitadelActionMethod<"applyStack">;
  rollback: CitadelActionMethod<"rollbackStack">;
  rollbackStack: CitadelActionMethod<"rollbackStack">;
};

type CitadelScriptTrigger = \`\${ApiTypes.ScriptRunTrigger}\`;
type CitadelHttpMethod = "GET" | "POST" | "PATCH" | "PUT" | "DELETE" | string;

interface CitadelScriptRun {
  id: string;
  scriptId: string;
  scriptName: string;
  trigger: CitadelScriptTrigger;
  queuedAt: string;
  /** Publish a public value for later steps. Use a literal name. Citadel detects its type from this code. */
  setOutput(name: string, value: string | number | boolean | string[]): void;
}

type CitadelScriptClient = Omit<CitadelGeneratedResourceGroups, "deployments" | "stacks"> & {
  request(method: "GET", path: "/api/v1/deployments"): Promise<ApiTypes.DeploymentsView>;
  request(method: "GET", path: "/api/v1/stacks"): Promise<ApiTypes.StacksView>;
  request(
    method: "POST",
    path: "/api/v1/deployments/apply",
    body: CitadelScriptJsonInput<ApiTypes.ApplyDeploymentInput>,
  ): Promise<ApiTypes.DeploymentStreamItem[]>;
  request(method: "POST", path: "/api/v1/stacks/apply", body: CitadelScriptJsonInput<ApiTypes.ApplyStackInput>): Promise<ApiTypes.StackStreamItem[]>;
  request(
    method: "POST",
    path: "/api/v1/stacks/rollback",
    body: CitadelScriptJsonInput<ApiTypes.RollbackStackInput>,
  ): Promise<ApiTypes.StackStreamItem[]>;
  request<TResponse = unknown, TBody = unknown>(
    method: CitadelHttpMethod,
    path: string,
    body?: TBody,
  ): Promise<TResponse>;
  get(path: "/api/v1/deployments"): Promise<ApiTypes.DeploymentsView>;
  get(path: "/api/v1/stacks"): Promise<ApiTypes.StacksView>;
  get<TResponse = unknown>(path: string): Promise<TResponse>;
  post(path: "/api/v1/deployments/apply", body: CitadelScriptJsonInput<ApiTypes.ApplyDeploymentInput>): Promise<ApiTypes.DeploymentStreamItem[]>;
  post(path: "/api/v1/stacks/apply", body: CitadelScriptJsonInput<ApiTypes.ApplyStackInput>): Promise<ApiTypes.StackStreamItem[]>;
  post(path: "/api/v1/stacks/rollback", body: CitadelScriptJsonInput<ApiTypes.RollbackStackInput>): Promise<ApiTypes.StackStreamItem[]>;
  post<TResponse = unknown, TBody = unknown>(path: string, body?: TBody): Promise<TResponse>;
  patch<TResponse = unknown, TBody = unknown>(path: string, body?: TBody): Promise<TResponse>;
  put<TResponse = unknown, TBody = unknown>(path: string, body?: TBody): Promise<TResponse>;
  delete<TResponse = unknown, TBody = unknown>(path: string, body?: TBody): Promise<TResponse>;
  api: CitadelGeneratedScriptApi;
  repositories: CitadelResourceGroup<"gitRepositories">;
  deployments: CitadelDeploymentsClient;
  stacks: CitadelStacksClient;
};

declare global {
  interface CitadelScriptInputs extends JsonObject {}
  const args: CitadelScriptInputs;
  const run: Readonly<CitadelScriptRun>;
  const citadel: Readonly<CitadelScriptClient>;

  namespace Citadel {
    export type Api = CitadelGeneratedApi;
    export type ResourceName = CitadelGeneratedResourceName;
    export type ResourceGroupName = CitadelGeneratedResourceGroupName;
    export type ApplyDeploymentInput = CitadelScriptJsonInput<ApiTypes.ApplyDeploymentInput>;
    export type ApplyStackInput = CitadelScriptJsonInput<ApiTypes.ApplyStackInput>;
    export type RollbackStackInput = CitadelScriptJsonInput<ApiTypes.RollbackStackInput>;
    export type PruneResource = \`\${ApiTypes.PruneResource}\`;
    export type PrunePlatformInput = CitadelScriptJsonInput<ApiTypes.PrunePlatformInput>;
    export type DeploymentStreamItem = ApiTypes.DeploymentStreamItem;
    export type DeploymentsView = ApiTypes.DeploymentsView;
    export type StackStreamItem = ApiTypes.StackStreamItem;
    export type StacksView = ApiTypes.StacksView;
  }
}

export {};
`;

let scriptTypesRegistration: Promise<void> | null = null;

// The Script form owns the script.mts model. Augment its globals only while
// mounted, without rewriting the model or restarting the TypeScript worker.
export function useScriptEditor(inputs: { name: string; type: string }[]) {
  const [defaults, setDefaults] = useState<Monaco['languages']['typescript']['typescriptDefaults']>();
  const configure = useCallback((monaco: Monaco) => {
    configureScriptEditor(monaco);
    setDefaults(monaco.languages.typescript.typescriptDefaults);
  }, []);
  const fields = inputs
    .filter(({ type }) => ['string', 'number', 'boolean', 'string[]'].includes(type))
    .map(({ name, type }) => JSON.stringify(name) + ': ' + type + ';')
    .join('\n');
  useEffect(() => {
    if (!defaults || !fields) return;
    const library = defaults.addExtraLib(
      'export {}; declare global { interface CitadelScriptInputs { ' + fields + ' } }',
      SCRIPT_INPUTS_URI,
    );
    return () => library.dispose();
  }, [defaults, fields]);
  return configure;
}

function configureScriptEditor(monaco: Monaco) {
  const ts = monaco.languages.typescript;
  const compilerOptions = {
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.NodeJs,
    // Monaco's public typings do not expose ModuleDetectionKind; 3 is Force.
    moduleDetection: MODULE_DETECTION_FORCE,
    allowNonTsExtensions: true,
    noEmit: true,
    strict: true,
  };

  ts.typescriptDefaults.setCompilerOptions({
    ...ts.typescriptDefaults.getCompilerOptions(),
    ...compilerOptions,
  });
  ts.javascriptDefaults.setCompilerOptions({
    ...ts.javascriptDefaults.getCompilerOptions(),
    ...compilerOptions,
    allowJs: true,
  });

  scriptTypesRegistration ??= registerScriptTypes(ts);
}

async function registerScriptTypes(ts: Monaco['languages']['typescript']) {
  const [{ default: apiTypesSource }, { default: resourcesSource }] = await Promise.all([
    import('@/api/generated/api.types.ts?raw'),
    import('@/api/generated/resources.ts?raw'),
  ]);

  ts.typescriptDefaults.addExtraLib(apiTypesSource, API_TYPES_URI);
  ts.typescriptDefaults.addExtraLib(resourcesSource, API_RESOURCES_URI);
  ts.typescriptDefaults.addExtraLib(scriptTypesSource, SCRIPT_TYPES_URI);
  ts.javascriptDefaults.addExtraLib(apiTypesSource, API_TYPES_URI);
  ts.javascriptDefaults.addExtraLib(resourcesSource, API_RESOURCES_URI);
  ts.javascriptDefaults.addExtraLib(scriptTypesSource, SCRIPT_TYPES_URI);
}
