use uuid::Uuid;

/// Only policy-scoped retention can exceed the usual 256 arguments. Each
/// protected run adds one tag, up to the policy limit of 1,000 runs.
pub fn is_retention_command(cmd: &[String]) -> bool {
    let [binary, operation, json, tag, policy, group, options @ ..] = cmd else {
        return false;
    };
    let runs = match options {
        [prune, runs @ ..] if prune == "--prune" => runs,
        [last, count, prune, runs @ ..]
            if last == "--keep-last"
                && prune == "--prune"
                && count
                    .parse::<usize>()
                    .is_ok_and(|n| n <= 1000 && runs.len() < n) =>
        {
            runs
        }
        _ => return false,
    };
    let valid_id = |s: &str, prefix: &str| {
        s.strip_prefix(prefix)
            .is_some_and(|id| id.len() == 36 && Uuid::parse_str(id).is_ok())
    };
    binary == "restic"
        && operation == "forget"
        && json == "--json"
        && tag == "--tag"
        && valid_id(policy, "citadel-policy-")
        && group == "--group-by="
        && (1..=1000).contains(&runs.len())
        && runs
            .iter()
            .all(|arg| valid_id(arg, "--keep-tag=backup-run:"))
}
