use crate::runs::logs::allow_net_authority;
use crate::service::source::script_source;
use crate::*;
use chrono::{DateTime, Utc};
use citadel_primitives::ActorId;
use citadel_primitives::schedule::schedule_is_due;
use uuid::Uuid;
fn input() -> ScriptConfiguration {
    ScriptConfiguration {
        executor: Default::default(),
        duplicate_source_id: None,
        name: "prune-images".to_owned(),
        description: None,
        code: "console.log('ok')".to_owned(),
        contract: Default::default(),
        default_args_json: Some("{}".to_owned()),
        enabled: true,
        schedule_enabled: false,
        schedule_cron: None,
        schedule_time_zone: None,
        webhook: None,
        timeout_seconds: Some(30),
        alert_on_failure: true,
        run_as_actor_id: None,
        tag_ids: vec![],
    }
}

#[test]
fn validates_json_timeout_schedule_and_default_actor() {
    let actor = ActorId::new(Uuid::now_v7());
    let mut valid = input();
    valid.validate(actor).unwrap();
    assert_eq!(valid.run_as_actor_id, Some(actor.value()));
    let mut invalid = input();
    invalid.default_args_json = Some("[]".to_owned());
    assert!(invalid.validate(actor).is_err());
    assert_eq!(
        allow_net_authority("http://127.0.0.1:8000"),
        "127.0.0.1:8000"
    );
    let mut invalid = input();
    invalid.schedule_enabled = true;
    assert!(invalid.validate(actor).is_err());
}

#[test]
fn schedules_are_free_and_automatic_placement_and_webhooks_remain_gated() {
    let mut proposed = input();
    proposed.schedule_enabled = true;
    proposed.schedule_cron = Some("*/5 * * * *".into());
    proposed.validate(ActorId::new(Uuid::now_v7())).unwrap();
    assert_eq!(proposed.schedule_time_zone.as_deref(), Some("UTC"));
    assert!(!changes_paid_configuration(None, &proposed));
    let current = Script {
        executor: Default::default(),
        id: Uuid::now_v7(),
        name: proposed.name.clone(),
        description: None,
        code: proposed.code.clone(),
        contract: Default::default(),
        default_args_json: "{}".into(),
        enabled: true,
        schedule_enabled: true,
        schedule_cron: proposed.schedule_cron.clone(),
        schedule_time_zone: "UTC".into(),
        webhook: None,
        timeout_seconds: 30,
        alert_on_failure: true,
        run_as_actor_id: proposed.run_as_actor_id.unwrap(),
        control_state: citadel_primitives::ResourceControlState::Idle,
        current_run_id: None,
        row_version: 1,

        updated_at: Utc::now(),
        last_scheduled_run_at: None,
        tags: vec![],
        latest_run: None,

        audit: citadel_primitives::AuditMetadata {
            created_at: Utc::now(),
            created_by_actor_id: citadel_primitives::ActorId::new(Uuid::now_v7()),
        },
    };
    let mut automatic = input();
    automatic.executor = ScriptExecutor::Automatic;
    // Creating or switching to Automatic is paid, even for a disabled script.
    automatic.enabled = false;
    assert!(changes_paid_configuration(None, &automatic));
    assert!(changes_paid_configuration(Some(&current), &automatic));
    let retained = Script {
        executor: ScriptExecutor::Automatic,
        ..current.clone()
    };
    assert!(!changes_paid_configuration(Some(&retained), &automatic));
    automatic.executor = ScriptExecutor::Core;
    assert!(!changes_paid_configuration(Some(&retained), &automatic));
    automatic.executor = ScriptExecutor::Agent {
        agent_id: Uuid::now_v7(),
    };
    assert!(!changes_paid_configuration(None, &automatic));
    assert!(!changes_paid_configuration(Some(&retained), &automatic));
    proposed.code = "console.log('changed');".into();
    assert!(!changes_paid_configuration(Some(&current), &proposed));
    proposed.schedule_cron = Some("*/10 * * * *".into());
    assert!(!changes_paid_configuration(Some(&current), &proposed));
    proposed.schedule_enabled = false;
    assert!(!changes_paid_configuration(Some(&current), &proposed));
    proposed.webhook = Some(serde_json::from_value(serde_json::json!({"enabled":true})).unwrap());
    assert!(changes_paid_configuration(None, &proposed));
    assert!(changes_paid_configuration(Some(&current), &proposed));
    let with_webhook = Script {
        webhook: proposed.webhook.clone(),
        ..current
    };
    assert!(!changes_paid_configuration(Some(&with_webhook), &proposed));
    proposed.webhook = Some(
        serde_json::from_value(serde_json::json!({"enabled":true,"secret":"changed"})).unwrap(),
    );
    assert!(changes_paid_configuration(Some(&with_webhook), &proposed));
    proposed.enabled = false;
    assert!(!changes_paid_configuration(Some(&with_webhook), &proposed));
}

#[test]
fn validates_webhook_authentication_and_bounded_configuration() {
    let actor = ActorId::new(Uuid::now_v7());
    let mut proposed = input();
    proposed.webhook = Some(
        serde_json::from_value(
            serde_json::json!({"enabled":true,"provider":"Generic","authScheme":"BearerToken"}),
        )
        .unwrap(),
    );
    assert!(proposed.validate(actor).is_err());
    proposed.webhook = Some(
            serde_json::from_value(serde_json::json!({"enabled":true,"provider":"Generic","authScheme":"BearerToken","secret":"webhook-shared-secret"})).unwrap(),
        );
    proposed.validate(actor).unwrap();
    proposed.schedule_cron = Some("*".repeat(129));
    assert!(proposed.validate(actor).is_err());
    proposed.schedule_cron = None;
    proposed.run_as_actor_id = Some(Uuid::nil());
    assert!(proposed.validate(actor).is_err());
}

#[test]
fn cron_supports_steps_ranges_lists_and_time_zones() {
    let now = DateTime::parse_from_rfc3339("2026-07-14T08:30:00Z")
        .unwrap()
        .with_timezone(&Utc);
    assert!(schedule_is_due(Some("30 10 * * 2"), "Europe/Paris", now));
    assert!(schedule_is_due(Some("*/15 8-10 * * 1,2"), "UTC", now));
    assert!(!schedule_is_due(Some("31 10 * * *"), "Europe/Paris", now));
    assert!(!schedule_is_due(Some("* * *"), "UTC", now));
}

#[test]
fn cron_restricted_days_match_dotnet_cron_schedule_tests() {
    for (expression, timestamp, expected) in [
        ("0 9 1 * 1", "2026-07-01T09:00:00Z", true),
        ("0 9 1 * 1", "2026-06-08T09:00:00Z", true),
        ("0 9 1 * 1", "2026-06-09T09:00:00Z", false),
        ("0 9 * * 1", "2026-06-08T09:00:00Z", true),
        ("0 9 * * 1", "2026-06-09T09:00:00Z", false),
        ("0 9 8 * *", "2026-06-08T09:00:00Z", true),
        ("0 9 8 * *", "2026-06-09T09:00:00Z", false),
        ("0 9 * * 0", "2026-06-07T09:00:00Z", true),
        ("0 9 * * 7", "2026-06-07T09:00:00Z", true),
    ] {
        let now = DateTime::parse_from_rfc3339(timestamp)
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            schedule_is_due(Some(expression), "UTC", now),
            expected,
            "{expression} at {timestamp}"
        );
    }
}

#[test]
fn log_redaction_masks_common_credentials() {
    let output =
        redact_logs("Bearer abc.def token=secret api_key=value password=hunter2 secret=hidden");
    assert_eq!(
        output,
        "Bearer [redacted] token=[redacted] api_key=[redacted] password=[redacted] secret=[redacted]"
    );
    assert_eq!(
        redact_logs("first\nBearer secret\npassword=value\nlast"),
        "first\nBearer [redacted]\npassword=[redacted]\nlast"
    );
}

#[test]
fn generated_script_exposes_typed_clients_without_persisting_the_token() {
    let now = Utc::now();
    let run = ScriptRun {
        executor: Default::default(),
        attempt_id: None,
        executor_id: None,
        cleanup_pending: false,
        id: Uuid::now_v7(),
        script_id: Uuid::now_v7(),
        script_name: "test".to_owned(),
        trigger: "Manual".to_owned(),
        status: crate::ScriptRunStatus::Running,
        run_as_actor_id: Uuid::now_v7(),
        triggered_by_actor_id: None,
        contract: Default::default(),
        outputs: Default::default(),
        args_json: r#"{"value":1,"__proto__":{"sample":true}}"#.to_owned(),
        code_snapshot: Some("console.log(args.value);".to_owned()),
        code_hash: "hash".to_owned(),
        timeout_seconds: 30,
        queued_at: now,
        started_at: Some(now),
        finished_at: None,
        duration_ms: None,
        exit_code: None,
        logs: None,
        error_message: None,
    };
    let source = script_source("http://127.0.0.1:8000/", "temporary-token", &run);
    assert!(source.contains("from \"citadel:sdk\""));
    assert!(!source.contains("listPlatforms"));
    assert!(!source.contains("fetch("));
    assert!(!source.contains("__citadelEndpointCatalog"));
    assert!(source.contains("temporary-token"));
    assert!(source.contains(
        r#"const args = globalThis.JSON.parse("{\"value\":1,\"__proto__\":{\"sample\":true}}");"#
    ));
    assert!(source.contains("setOutput(name, value)"));
    assert!(source.contains(crate::workspace::OUTPUT_FILE));
    assert!(source.ends_with("console.log(args.value);\n"));
}

#[test]
fn sandbox_and_agent_reject_oversized_invalid_and_credential_bearing_outputs() {
    let decode = |bytes: &[u8]| ScriptRunResult::decode_outputs(bytes, "fixture-secret");
    assert_eq!(decode(b"").unwrap().len(), 0);
    assert_eq!(decode(br#"{"ready":true}"#).unwrap()["ready"], true);
    assert!(decode(br#"{"value":"fixture-\u0073ecret"}"#).is_none());
    assert!(decode(br#"{"api_key":"value"}"#).is_none());
    assert!(decode(br#"{"sample":{"nested":"value"}}"#).is_none());
    assert!(decode(br#"{"sample":["token=hidden"]}"#).is_none());
    assert!(decode(b"[]").is_none());
    assert!(decode(b"{").is_none());
    let mut bytes = b"{}".to_vec();
    bytes.resize(crate::workspace::MAX_OUTPUT_BYTES, b' ');
    assert!(decode(&bytes).is_some());
    bytes.push(b' ');
    assert!(decode(&bytes).is_none());
}

#[test]
fn configuration_copy_requires_disabled_triggers_and_current_actor() {
    let actor = ActorId::new(Uuid::now_v7());
    let mut copy = input();
    copy.duplicate_source_id = Some(Uuid::now_v7());
    assert!(copy.validate(actor).is_err());
    copy.enabled = false;
    copy.validate(actor).unwrap();
    assert_eq!(copy.run_as_actor_id, Some(actor.value()));
    let mut forged = copy.clone();
    forged.run_as_actor_id = Some(Uuid::now_v7());
    assert!(forged.validate(actor).is_err());
    let mut forged = copy.clone();
    forged.schedule_enabled = true;
    forged.schedule_cron = Some("0 * * * *".into());
    assert!(forged.validate(actor).is_err());
    copy.webhook = Some(serde_json::from_value(serde_json::json!({"enabled": false})).unwrap());
    assert!(copy.validate(actor).is_err());
}

#[test]
fn default_network_allowance_is_limited_to_the_core_port() {
    assert_eq!(
        allow_net_authority("https://core.example"),
        "core.example:443"
    );
    assert_eq!(
        allow_net_authority("http://core.example"),
        "core.example:80"
    );
    assert_eq!(allow_net_authority("https://[::1]"), "[::1]:443");
    assert_eq!(
        allow_net_authority("https://core.example:8443"),
        "core.example:8443"
    );
    assert!(allow_net_authority("not-an-origin").is_empty());
    assert!(allow_net_authority("https://user:pass@core.example").is_empty());
}

#[test]
fn public_contract_requires_typed_inputs_preserves_defaults_and_bounds_results() {
    use ScriptValueType::{Boolean, Number, String as Text, Strings};
    use serde_json::json;
    let contract = ScriptContract {
        inputs: [("dryRun".into(), Boolean), ("ids".into(), Strings)].into(),
        outputs: [("count".into(), Number), ("version".into(), Text)].into(),
    };
    let defaults = json!({"dryRun":true});
    assert!(contract.validate(&defaults, false).is_ok());
    assert!(contract.validate(&defaults, true).is_err());
    let resolved = contract
        .arguments(defaults.clone(), &json!({"ids":["x"]}))
        .unwrap();
    assert_eq!(resolved, json!({"dryRun":true,"ids":["x"]}));
    assert_eq!(
        contract
            .arguments(resolved, &json!({"dryRun":false}))
            .unwrap()["dryRun"],
        false
    );
    for args in [
        json!({}),
        json!({"ids":"x"}),
        json!({"ids":[1]}),
        json!({"ids":[],"extra":false}),
    ] {
        assert!(contract.arguments(defaults.clone(), &args).is_err());
    }
    let mut result: ScriptValues =
        [("count".into(), json!(0)), ("version".into(), json!("1.0"))].into();
    contract.validate_outputs(&result).unwrap();
    result.insert("version".into(), json!("token=hidden"));
    assert!(contract.validate_outputs(&result).is_err());
    result.insert("version".into(), json!(1));
    assert!(contract.validate_outputs(&result).is_err());
    result.remove("version");
    contract.validate_outputs(&result).unwrap();
    result.insert("unexpected".into(), json!("value"));
    assert!(contract.validate_outputs(&result).is_err());
    assert!(!Number.accepts(&json!(9_007_199_254_740_992_u64)));
    assert!(!Strings.accepts(&json!(vec!["x"; 65])));
    for name in [
        "constructor",
        "private_key",
        "apiToken",
        "__proto__",
        "not-valid",
        "3rd",
    ] {
        assert!(!public_field_name(name));
    }
    for private in [
        "https://user:pass@example.org",
        "password: literal",
        "-----BEGIN PRIVATE KEY-----",
        "Authorization: Bearer abc",
        "https://example.org/?token=value",
    ] {
        assert!(!Text.accepts(&json!(private)));
    }
    for key in ["passphrase", "access_Key", "authorization", "PAT"] {
        assert!(!public_field_name(key));
    }
    // Existing argument objects are accepted unchanged for untyped Scripts.
    let untyped = json!({"payload":{"value":true}});
    assert_eq!(
        ScriptContract::default()
            .arguments(defaults, &untyped)
            .unwrap(),
        untyped
    );
}

#[test]
fn script_code_owns_the_output_contract_on_save_and_removal() {
    use ScriptValueType::{Boolean, Number, String as Text, Strings};
    let actor = ActorId::new(Uuid::now_v7());
    let mut script = input();
    script.contract.inputs.insert("tag".into(), Text);
    script.contract.outputs.insert("stale".into(), Boolean);
    script.code = r#"
        const image = `nginx:${args.tag}`;
        // run.setOutput("comment", 1)
        const ignored = 'run.setOutput("message", 2)';
        other.run.setOutput("other", false);
        run.setOutput("image", image);
        run.setOutput('ready', true);
        run.setOutput('version', 42);
        run.setOutput("labels", [image, args.tag]);
        const branch: string = await fetchBranch();
        if (branch) run.setOutput("branch", branch);
        run.setOutput("count", (await count()) as number);
        run.setOutput("tag", args.tag);
    "#
    .into();
    script.validate(actor).unwrap();
    assert_eq!(
        script.contract.outputs,
        [
            ("image".into(), Text),
            ("ready".into(), Boolean),
            ("version".into(), Number),
            ("labels".into(), Strings),
            ("branch".into(), Text),
            ("count".into(), Number),
            ("tag".into(), Text)
        ]
        .into()
    );
    script.code = "console.log('no results')".into();
    script.validate(actor).unwrap();
    assert!(script.contract.outputs.is_empty());
    assert_eq!(script.contract.inputs["tag"], Text);
}

#[test]
fn output_detection_rejects_ambiguous_types_and_unsafe_names_with_line_numbers() {
    for code in [
        "run.setOutput(args.key, true)",
        "run.setOutput('token', 'secret')",
        "run.setOutput('exitCode', 0)",
        "run.setOutput('value', await load())",
        "run.setOutput('value', ['x', false])",
        "run.setOutput('value', true); run.setOutput('value', 1)",
        "run.setOutput('value',",
    ] {
        let err = ScriptContract::default()
            .detect_outputs(&format!("\n{code}"))
            .unwrap_err();
        assert!(err.to_string().contains("Line 2"), "{code} {err}");
    }
    let code = (0..17)
        .map(|i| format!("run.setOutput('x{i}', 1);"))
        .collect::<String>();
    assert!(ScriptContract::default().detect_outputs(&code).is_err());
}

#[test]
fn output_types_are_scoped_and_only_emitted_fields_require_runtime_values() {
    let mut contract = ScriptContract::default();
    contract
        .detect_outputs(
            r#"
        const value = 42;
        function ignore(run: Other) { run.setOutput("shadow", false); }
        if (value) { const value = true; run.setOutput("inside", value); }
        run.setOutput("outside", value);
        run.setOutput("computed", value > 0);
        run.setOutput("computed", false);
        const names: string[] = await load();
        run.setOutput("list", names);
    "#,
        )
        .unwrap();
    assert_eq!(contract.outputs.len(), 4);
    assert_eq!(contract.outputs["inside"], ScriptValueType::Boolean);
    assert_eq!(contract.outputs["outside"], ScriptValueType::Number);
    assert_eq!(contract.outputs["list"], ScriptValueType::Strings);
    contract
        .validate_outputs(&[("outside".into(), serde_json::json!(42))].into())
        .unwrap();
    let error = contract
        .validate_outputs(&[("inside".into(), serde_json::json!("untrusted"))].into())
        .unwrap_err();
    assert!(error.contains("inside") && !error.contains("untrusted"));
}

#[test]
fn editor_references_follow_source_order_and_utf16_columns_without_executing_code() {
    let mut contract = ScriptContract::default();
    contract
        .inputs
        .insert("tag".into(), ScriptValueType::String);
    let code = r#"// args.ignore
"😀"; args.tag; args["tag"];
function local(args: any) { return args.ignore; }
const example = 'args.ignore';
if (args.ready) run.setOutput("image", args['tag']);
else run.setOutput("image", "fallback");
args[key]; args.token; list.map(args => args.skip);"#;
    let preview = contract.preview(code);
    assert_eq!(preview.issue, None);
    assert_eq!(contract.outputs["image"], ScriptValueType::String);
    let refs = preview
        .references
        .iter()
        .map(|r| (r.name.as_str(), r.output, r.line, r.column))
        .collect::<Vec<_>>();
    assert_eq!(
        refs,
        [
            ("tag", false, 2, 12),
            ("tag", false, 2, 23),
            ("ready", false, 5, 10),
            ("image", true, 5, 32),
            ("tag", false, 5, 46),
            ("image", true, 6, 21)
        ]
    );
}

#[test]
fn preview_keeps_inputs_on_output_errors_and_bounds_reference_metadata() {
    let mut contract = ScriptContract::default();
    let preview = contract.preview("run.setOutput('image', args.image); console.log(args.other)");
    assert!(
        preview
            .issue
            .unwrap()
            .contains("Configure the “image” input")
    );
    assert!(!preview.truncated);
    assert_eq!(preview.references.len(), 3);
    assert!(!preview.references[1].output);
    let preview = contract.preview(&"args.tag;".repeat(513));
    assert!(preview.truncated);
    assert_eq!(preview.references.len(), 512);
    assert!(!contract.preview("args.name").truncated);
    let partial = contract.preview("args.name; const unfinished =");
    assert!(partial.truncated && partial.issue.is_some());
    assert!(partial.inferred_inputs.is_empty());
}

#[test]
fn editor_suggests_only_consistent_public_input_types_without_changing_the_contract() {
    use ScriptValueType::{Boolean, Number, String as Text, Strings};
    let mut contract = ScriptContract::default();
    let preview = contract.preview(r#"
        console.log(args.image, args.timestamp, JSON.stringify(args.tags));
        if (args.image !== "nginx:1.27" || true !== args['ready'] || args.version !== 42) throw Error();
        if (!Array.isArray(args.tags) || !args.timestamp) throw Error();
        const timestamp: string = args.createdAt;
        const names: Array<string> = (args.names);
        const limit = args.limit as number;
        const flagged = args.flagged satisfies boolean;
        if (typeof args.duration !== 'number' || "string" === typeof args.label) throw Error();
        if (typeof args.data === 'object' || typeof args.other === string) throw Error();
        if (args.conflict === true || args.conflict === 2 || args.conflict === true) throw Error();
        if (args.convert == 3 || args.password === "example") throw Error();
        function nested(args: any) { return args.other === true; }
        console.log(String(args.unknown));
    "#);
    assert_eq!(preview.issue, None);
    assert_eq!(
        preview.inferred_inputs,
        [
            ("image".into(), Text),
            ("ready".into(), Boolean),
            ("version".into(), Number),
            ("tags".into(), Strings),
            ("createdAt".into(), Text),
            ("names".into(), Strings),
            ("limit".into(), Number),
            ("flagged".into(), Boolean),
            ("duration".into(), Number),
            ("label".into(), Text),
        ]
        .into()
    );
    assert!(contract.inputs.is_empty());
    let partial = contract.preview(&"args.test === true;".repeat(513));
    assert!(partial.truncated && partial.inferred_inputs.is_empty());
}

#[test]
fn ambiguous_expressions_require_explicit_output_types() {
    for code in [
        "const Number = () => 'text'; run.setOutput('n', Number());",
        "run.setOutput('n', Number()); function Number() { return 'text'; }",
        "run.setOutput('n', -1n);",
        "run.setOutput('text', JSON.stringify(undefined));",
    ] {
        assert!(
            ScriptContract::default().detect_outputs(code).is_err(),
            "{code}"
        );
    }
    let mut contract = ScriptContract::default();
    contract
        .detect_outputs(
            "run.setOutput('n', -42); run.setOutput('text', JSON.stringify(args) as string);",
        )
        .unwrap();
    assert_eq!(contract.outputs["n"], ScriptValueType::Number);
    assert_eq!(contract.outputs["text"], ScriptValueType::String);
}
