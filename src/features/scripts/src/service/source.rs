use crate::*;

pub(crate) fn script_source(base_url: &str, token: &str, run: &ScriptRun) -> String {
    let base_url =
        serde_json::to_string(base_url.trim_end_matches('/')).expect("string serializes");
    let token = serde_json::to_string(token).expect("string serializes");
    let run_json = serde_json::json!({
        "id": run.id,
        "scriptId": run.script_id,
        "scriptName": run.script_name,
        "trigger": run.trigger,
        "queuedAt": run.queued_at,
    });
    format!(
        r#"import {{ createCitadelClient as __citadelCreateClient }} from "citadel:sdk";
const __citadelBaseUrl = {base_url};
const __citadelToken = {token};
const citadel = __citadelCreateClient({{ baseUrl: __citadelBaseUrl, token: __citadelToken }});
const args = globalThis.JSON.parse({args});
const run = (() => {{
    const {{ Object, URL, Array, Number, TextEncoder, JSON, Deno, Error }} = globalThis;
    const outputs = Object.create(null);
    const path = new URL("./{output_file}", import.meta.url);
    return Object.freeze({{ ...{run_json}, setOutput(name, value) {{
        if (typeof name !== "string" || !/^[a-zA-Z][a-zA-Z0-9_]{{0,63}}$/.test(name))
            throw new Error("Invalid Script output name.");
        if (typeof value !== "string" && typeof value !== "boolean" && !Number.isFinite(value)
            && !(Array.isArray(value) && value.every(item => typeof item === "string")))
            throw new Error("Invalid Script output value.");
        outputs[name] = Array.isArray(value) ? [...value] : value;
        const bytes = new TextEncoder().encode(JSON.stringify(outputs));
        if (bytes.length > {limit}) throw new Error("Script outputs exceed {limit} bytes.");
        Deno.writeFileSync(path, bytes, {{ create: false }});
    }} }});
}})();

{code}
"#,
        args = serde_json::to_string(&run.args_json).expect("string serializes"),
        output_file = workspace::OUTPUT_FILE,
        limit = workspace::MAX_OUTPUT_BYTES,
        code = run
            .code_snapshot
            .as_deref()
            .expect("Execution claims include code"),
    )
}
