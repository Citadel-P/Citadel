#!/usr/bin/env bash
# CI-only: owns a disposable PostgreSQL container and preserves fixture isolation.
set -euo pipefail
export CITADEL_CI_LOG_DIRECTORY="${RUNNER_TEMP:?RUNNER_TEMP must be set}/ci-tests"
mkdir -p "$CITADEL_CI_LOG_DIRECTORY"
sequence=0
run_cargo() {
  sequence=$((sequence + 1))
  bash .github/scripts/run-ci-check.sh "database-${BASHPID}-${sequence}" 600 cargo "$@"
}

container="citadel-ci-postgres-${GITHUB_RUN_ID:-local}-${BASHPID}"
owned=false
cleanup() {
  status=$?
  trap - EXIT
  if [[ "$owned" != true ]]; then exit "$status"; fi
  if (( status != 0 )); then
    # Fixture connection state only; never dump SQL text, environment or records.
    timeout --kill-after=5s 15s docker exec "$container" psql -h 127.0.0.1 -U citadel_test -d citadel_authorization \
      -c "SELECT datname, pid, state, wait_event_type, wait_event, now() - query_start AS query_age, pg_blocking_pids(pid) AS blockers FROM pg_stat_activity WHERE backend_type = 'client backend'" \
      > "$CITADEL_CI_LOG_DIRECTORY/database-waits.log" 2>&1 || true
  fi
  if timeout --kill-after=5s 30s docker rm -f -v "$container" >/dev/null; then
    :
  else
    cleanup_status=$?
    echo "::error::Could not remove owned fixture $container (exit $cleanup_status)."
    if (( status == 0 )); then status=$cleanup_status; fi
  fi
  exit "$status"
}
trap cleanup EXIT
docker create --name "$container" \
  --publish 127.0.0.1::5432 \
  --env POSTGRES_USER=citadel_test \
  --env POSTGRES_PASSWORD=citadel_test \
  --env POSTGRES_DB=citadel_authorization \
  postgres@sha256:cac45fb483caee3668946088a1c0532db89d5285c28dbfeac889b4068296e06f \
  -c shared_preload_libraries=pg_stat_statements
owned=true
timeout --kill-after=5s 60s docker start "$container"
for _ in {1..60}; do
  if docker exec "$container" pg_isready -h 127.0.0.1 -U citadel_test -d citadel_authorization; then
    break
  fi
  sleep 1
done
docker exec "$container" psql -h 127.0.0.1 -U citadel_test -d citadel_authorization \
  -v ON_ERROR_STOP=1 -c 'CREATE EXTENSION pg_stat_statements'
port=$(docker port "$container" 5432/tcp | cut -d: -f2)
export CITADEL_WORKLOAD_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_authorization"
export CITADEL_IDENTITY_DATABASE_URL="$CITADEL_WORKLOAD_DATABASE_URL"
export CITADEL_PLATFORM_DATABASE_URL="$CITADEL_WORKLOAD_DATABASE_URL"
export CITADEL_EXECUTION_DATABASE_URL="$CITADEL_WORKLOAD_DATABASE_URL"
export CITADEL_REQUIRE_QUERY_COUNTS=1
# The migration checksum test intentionally corrupts its journal.
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_migrations
export CITADEL_TEST_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_migrations"
: "${CITADEL_IDENTITY_DATABASE_URL:?}" "${CITADEL_EXECUTION_DATABASE_URL:?}" "${CITADEL_TEST_DATABASE_URL:?}"
# Keep workspace feature resolution identical to the unit-test build.
run_cargo test --locked --workspace --test deployments_http \
  deployment_endpoints_enforce_auth_and_persist_the_crud_lifecycle -- --ignored --exact --nocapture
CITADEL_PREFLIGHT_PG19_CONTAINER="$container" CITADEL_PREFLIGHT_PG19_USER=citadel_test \
  PYTHONPATH=test/release python3 -m unittest -v test_development.JournalTests.test_read_only_pg19_inspection
stack_test=stack_endpoints_enforce_auth_and_persist_apply_release_and_delete
run_cargo test --locked --workspace --test stacks_http "$stack_test" -- --ignored --exact --list | grep -Fx "$stack_test: test"
run_cargo test --locked --workspace --test stacks_http "$stack_test" -- --ignored --exact --test-threads=1
run_cargo test --locked --workspace --test identity_authorization_differential -- --ignored --test-threads=1
run_cargo test --locked --workspace --test deployment_apply_persistence -- --ignored --test-threads=1
direct_drift=grouped_drift_discards_successful_reply_from_replaced_direct_client
run_cargo test --locked --workspace --test agent_mutations "$direct_drift" -- --ignored --exact --list | grep -Fx "$direct_drift: test"
run_cargo test --locked --workspace --test agent_mutations "$direct_drift" -- --ignored --exact --test-threads=1
run_cargo test --locked -p citadel-adapters --lib clean_service_check_preserves_sibling_evidence_and_rejects_delayed_full_check -- --ignored
run_cargo test --locked -p citadel-adapters --lib platforms::security::scan_tests:: -- --ignored --test-threads=1
run_cargo test --locked --workspace --test stack_persistence --test platform_inventory_persistence -- --ignored --test-threads=1
# The HTTP suite migrates this empty database once and clones it before seeding
# each fixture. The template is owned by this disposable PostgreSQL container.
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_platform_template
CITADEL_PLATFORM_HTTP_USE_TEMPLATE=1 bash .github/scripts/run-ci-check.sh database-platforms-http 900 \
  cargo test --locked --workspace --test platforms_http -- --ignored --test-threads=1
run_cargo test --locked --workspace --test edge_transport -- --ignored --test-threads=1
run_cargo test --locked --workspace --test backup_source_discovery -- --ignored --test-threads=1
run_cargo test --locked --workspace --test mfa_http --test oidc_http --test users_http --test teams_http --test roles_http -- --ignored --test-threads=1
# Startup-bound Instance choices and actual logger initialization need the owned database.
run_cargo test --locked --workspace --test bootstrap_process instance_settings:: -- --ignored --test-threads=1
run_cargo test --locked --workspace --test configuration log_format_and_color_are_independent_and_piped_output_defaults_to_text -- --ignored --exact --test-threads=1
# Copy catalog reads include all authorized workloads. Keep them separate
# from earlier inventory fixtures that intentionally seed partial rows.
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_resource_copies
(
  export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_resource_copies"
  run_cargo test --locked --workspace --test execution_resources_http resource_copies -- --ignored --test-threads=1
)
# Dashboard cases exercise instance-wide listings and home defaults.
dashboard_fixture=0
for test_name in \
    shared_accounts_can_read_dashboards_but_cannot_change_them \
    activity::dashboard_activity_tracks_committed_changes_and_current_audience \
    dashboard_sharing_enforces_visibility_revision_and_entitlement \
    dashboard_visibility_revisions_and_defaults_follow_the_viewer \
    fleet_ranks_before_limiting_and_counts_only_visible_owners \
    attention::attention_matches_image_digests_without_repository_prefixes \
    attention::backup_attention_uses_authorized_schedules_and_observed_storage \
    attention::host_security_uses_readable_reports_independently_of_alerts \
    attention_tracks_current_security_checks_for_visible_workloads \
    widget_sources_enforce_access_and_upcoming_orders_enabled_schedules; do
  dashboard_fixture=$((dashboard_fixture + 1))
  database="citadel_dashboards_$dashboard_fixture"
  docker exec "$container" createdb -h 127.0.0.1 -U citadel_test "$database"
  (
    export CITADEL_DASHBOARD_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/$database"
    run_cargo test --locked --workspace --test dashboards_http "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
    run_cargo test --locked --workspace --test dashboards_http "$test_name" -- --ignored --exact --test-threads=1
  )
done
# These ignored fixtures exercise real completion transactions and fault injection.
for selection in \
  'activities_http recent_activity_filters_before_limit_for_a_seeded_viewer' \
  'swarm_services_http managed_swarm_service_endpoints_enforce_auth_and_persist_lifecycle' \
  'deployment_persistence deployment_file_import_is_atomic' \
  'swarm_service_persistence authoritative_swarm_observation_completes_or_fails_operations_once managed_swarm_service_crud_projection_and_operation_state_are_persisted' \
  'stacks_http task_ownership::webhook_worker_does_not_readmit_unconfirmed_compose_or_swarm_apply task_ownership::repeated_branch_receipts_preserve_runtime_failure_budget task_ownership::initial_apply_locks_platform_before_stack task_ownership::sha_less_webhook_retry_does_not_restart_a_manually_applied_and_stopped_stack task_ownership::fresh_sha_less_webhook_survives_an_in_flight_apply task_ownership::sha_less_follow_up_for_an_unchanged_branch_keeps_a_stopped_stack task_ownership::sha_less_delivery_during_a_branch_check_is_applied_once task_ownership::failed_branch_lookup_defers_without_restarting_a_stopped_stack task_ownership::sha_less_webhook_applies_the_checked_revision_with_one_sync task_ownership::redundant_settlement_and_explicit_delivery_share_lock_order task_ownership::sha_less_lookup_cannot_replace_a_newer_manual_apply task_ownership::sha_less_lookup_makes_progress_with_deliveries_and_skips_offline_platforms task_ownership::explicit_branch_reset_survives_an_active_branch_lookup task_ownership::changed_path_receipt_survives_an_unrecorded_materialized_revision task_ownership::offline_webhook_jobs_do_not_fill_the_ready_batch task_ownership::conflicting_project_receipts_leave_room_for_other_stacks' \
  'stack_webhooks stack_webhook_queue_is_fenced_atomic_bounded_and_settled_with_apply' \
  'secret_use_authorization known_secret_ids_cannot_cross_scopes_and_resolution_rechecks_grants' \
  'resource_metadata_persistence metadata_mutations_are_atomic_and_credentials_are_protected concurrent_tag_creation_keeps_one_normalized_name' \
  'secret_value_resolution providers::scoped_credentials_switch_deduplicate_and_recheck_grants backup_password_pins_vault_destination_but_allows_token_rotation internal_and_vault_kv_v2_secrets_resolve_without_disclosing_stored_tokens bindings::only_winning_bindings_resolve_secrets_for_all_workloads bindings::optional_stack_reference_checks_delivery_and_grants_when_a_winner_appears transport::shared_resolvers_reuse_vault_transport_without_caching_tokens_values_or_grants transport::probe_requires_a_token_lookup_and_never_renders_the_response transport::one_connection_pool_allows_revocation_while_a_record_is_read' \
  'credential_lifecycle material_rotation_wakes_only_affected_images_after_commit shared_login_rotation_respects_grants_and_visible_usage concurrent_attachment_and_deletion_cannot_both_commit disabled_and_hidden_registries_still_protect_their_shared_login' \
  'registries_http native_registry_contracts_preserve_credentials_permissions_and_default_protection' \
  'resources_http metadata_endpoints_enforce_authorization_and_persist_complete_lifecycles' \
  'execution_resources_http resource_endpoints_authorize_validate_and_persist_lifecycles' \
  'resource_schedules catalog_changes_require_commit_and_failed_admission_can_retry' \
  'idle_worker_queries concurrent_automation_admissions_share_only_reads_that_have_yet_to_start' \
  'script_execution script_claim_is_exclusive_and_interrupted_runs_recover' \
  'build_execution build_runs_claim_once_persist_results_cancel_and_recover' \
  'backup_execution backup_claims_are_repository_exclusive_and_late_results_do_not_overwrite_recovery' \
  'alert_persistence durable_observation_recovers_missed_wakes_and_does_not_evaluate_twice_after_ack_failure tag_filter::tagged_alerts_require_both_grants_before_pagination'; do
  read -r -a cases <<< "$selection"
  target=${cases[0]}
  # Recovery and receipt consumption inspect shared queues; each fixture
  # gets a fresh execution database, separate from authorization tests.
  database="citadel_$target"
  if [[ "$target" == credential_lifecycle ]]; then database=citadel_credentials_lifecycle; fi
  docker exec "$container" createdb -h 127.0.0.1 -U citadel_test "$database"
  (
    export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/$database"
    case "$target" in
      credential_lifecycle) export CITADEL_CREDENTIALS_DATABASE_URL="$CITADEL_EXECUTION_DATABASE_URL" ;;
      registries_http) export CITADEL_REGISTRIES_DATABASE_URL="$CITADEL_EXECUTION_DATABASE_URL" ;;
      resources_http|secret_use_authorization|resource_metadata_persistence) export CITADEL_METADATA_DATABASE_URL="$CITADEL_EXECUTION_DATABASE_URL" ;;
      stacks_http|swarm_services_http|swarm_service_persistence|deployment_persistence) export CITADEL_WORKLOAD_DATABASE_URL="$CITADEL_EXECUTION_DATABASE_URL" ;;
    esac
    if [[ "$target" == credential_lifecycle ]]; then
      test_name=connectors::registries::digest::tests::compose_dispatch_scopes_auth_and_does_not_retry_denials
      run_cargo test --locked -p citadel-adapters --lib "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
      run_cargo test --locked -p citadel-adapters --lib "$test_name" -- --ignored --exact --test-threads=1
    fi
    if [[ "$target" == swarm_services_http ]]; then
      docker exec "$container" psql -h 127.0.0.1 -U citadel_test -d "$database" -v ON_ERROR_STOP=1 -c 'CREATE EXTENSION pg_stat_statements'
    fi
    for test_name in "${cases[@]:1}"; do
      run_cargo test --locked --workspace --test "$target" "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
      run_cargo test --locked --workspace --test "$target" "$test_name" -- --ignored --exact --test-threads=1
    done
  )
done
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_git_execution
(
  export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_git_execution"
  # Includes schedule-edit races, unchanged ref observations and dependent Stack checks.
  test_name=schedule_edit::admission_rechecks_repository_edits_committed_after_selection
  run_cargo test --locked --workspace --test git_repository_execution "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
  run_cargo test --locked --workspace --test git_repository_execution -- --ignored --test-threads=1
)
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_schedule_edits
(
  export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_schedule_edits"
  test_name=workers::schedules::postgres_tests::committed_stack_edits_wake_git_and_the_authorized_schedule_catalog
  run_cargo test --locked -p citadel-server --lib "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
  run_cargo test --locked -p citadel-server --lib "$test_name" -- --ignored --exact --test-threads=1
)
# The platform flush test creates its own child database from the execution fixture.
test_name=platform_flush::shared_parent_validation_is_transaction_local_and_preserves_incident_state
run_cargo test --locked -p citadel-adapters --test alert_persistence "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
run_cargo test --locked -p citadel-adapters --test alert_persistence "$test_name" -- --ignored --exact --test-threads=1
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_alert_flush
docker exec "$container" psql -h 127.0.0.1 -U citadel_test -d citadel_alert_flush -v ON_ERROR_STOP=1 -c 'CREATE EXTENSION pg_stat_statements'
(
  export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_alert_flush"
  for test_name in platform_flush::cold_metric_flush_completes_with_one_query_connection \
      platform_replay::metric_flush_replays_the_single_observation_transitions; do
    run_cargo test --locked -p citadel-adapters --test alert_persistence "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
    run_cargo test --locked -p citadel-adapters --test alert_persistence "$test_name" -- --ignored --exact --test-threads=1
  done
)
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_alert_updates
(
  export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_alert_updates"
  for test_name in \
    update_resolution::supersession::unchanged_update_rechecks_fence_delayed_targets_across_restart_without_extending_cooldown \
    update_resolution::supersession::update_targets_supersede_atomically_after_cooldown_and_preserve_acknowledgments \
    update_resolution::supersession::update_recheck_repairs_existing_open_targets_without_replacing_current_or_other_incidents \
    update_resolution::supersession::update_supersession_rolls_back_with_delivery_failure_and_retries_durably; do
    run_cargo test --locked --workspace --test alert_persistence "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
  done
  run_cargo test --locked --workspace --test alert_persistence update_resolution:: -- --ignored --test-threads=1
)
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_update_test_team_alerts
(
  export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_update_test_team_alerts"
  test_name=update_alerts::viewer_and_operator_see_only_alerts_with_readable_owners_and_cannot_manage_them
  run_cargo test --locked -p citadel-server --test execution_resources_http "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
  run_cargo test --locked -p citadel-server --test execution_resources_http "$test_name" -- --ignored --exact --test-threads=1
)
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_update_test_availability
(
  export CITADEL_EXECUTION_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_update_test_availability"
  test_name=instance_updates::instance_availability_uses_seeded_community_rules_and_existing_outbox
  run_cargo test --locked -p citadel-adapters --test alert_persistence "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
  run_cargo test --locked -p citadel-adapters --test alert_persistence "$test_name" -- --ignored --exact --test-threads=1
)
# Inventory changes other fixture connectors: isolate these library tests,
# and keep execution serial. This does not replace platforms_http above.
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_runtime_platforms
(
  export CITADEL_PLATFORM_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_runtime_platforms"
  for test_name in \
    workers::platforms::state_delta_tests::lifecycle_events_use_no_docker_reads_and_unknown_identity_stays_container_scoped \
    workers::platforms::state_delta_tests::local_and_direct_bursts_commit_once_and_publish_six_ids \
    workers::platforms::inventory_tests::daemon_bursts_coalesce_and_events_during_refresh_schedule_one_follow_up \
    workers::statistics::tests::partial_agent_readings_preserve_disk_history_and_cross_the_alert_threshold; do
    run_cargo test --locked --workspace --lib "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
    run_cargo test --locked --workspace --lib "$test_name" -- --ignored --exact --test-threads=1
  done
)
test_name=workers::notifications::postgres_tests::every_fixed_topic_obeys_commit_and_rollback
run_cargo test --locked -p citadel-server --lib "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
run_cargo test --locked -p citadel-server --lib "$test_name" -- --ignored --exact --test-threads=1
cancellation_test=persistence::postgres::identity::authorization_cache::tests::cancelled_commits_preserve_acl_fencing_and_session_notifications
run_cargo test --locked -p citadel-adapters --lib "$cancellation_test" -- --ignored --exact --list | grep -F "$cancellation_test: test"
run_cargo test --locked -p citadel-adapters --lib "$cancellation_test" -- --ignored --exact --test-threads=1
run_cargo test --locked -p citadel-database --test migrations -- --ignored --test-threads=1

# Statistics retries and history run on their own database, separate from retention.
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_stats_history
(
  export CITADEL_STATISTICS_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_stats_history"
  run_cargo test --locked -p citadel-adapters --test stats_batch_persistence -- --ignored --test-threads=1
)

docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_job_history
(
  export CITADEL_STATISTICS_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_job_history"
  test_name=compaction_preserves_totals_retries_gaps_and_protects_mutable_hours
  run_cargo test --locked -p citadel-adapters --test job_history_persistence "$test_name" -- --ignored --exact --list | grep -Fx "$test_name: test"
  run_cargo test --locked -p citadel-adapters --test job_history_persistence "$test_name" -- --ignored --exact --test-threads=1
)

# Retention plans execute DELETE only against dedicated disposable fixtures.
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_stats_retention
(
  export CITADEL_STATISTICS_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_stats_retention"
  run_cargo test --locked -p citadel-adapters --lib persistence::postgres::maintenance::tests:: -- --ignored --test-threads=1
)
docker exec "$container" createdb -h 127.0.0.1 -U citadel_test citadel_copy_expiry
(
  export CITADEL_STATISTICS_DATABASE_URL="postgres://citadel_test:citadel_test@127.0.0.1:$port/citadel_copy_expiry"
  run_cargo test --locked -p citadel-adapters --test maintenance_retention -- --ignored --test-threads=1
)
