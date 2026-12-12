//! Docker output can quote file contents. Only fixed messages may cross a
//! private Stack's output boundary, even for apparently harmless identifiers.

pub fn workload_failure(detail: &str) -> Option<&'static str> {
    let line = detail.to_ascii_lowercase();
    let has = |markers: &[&str]| markers.iter().any(|marker| line.contains(marker));
    if has(&[
        "port is already allocated",
        "is already in use by service",
        "port already allocated",
    ]) || (line.contains("port ") && has(&["is already allocated", "address already in use"]))
    {
        Some("A published port is already in use. Choose a free published port and redeploy.")
    } else if line.contains("container name") && line.contains("already in use") {
        Some(
            "A container already uses this name. Choose a different name or check which workload owns it.",
        )
    } else if has(&[
        "pull access denied",
        "failed to pull image",
        "manifest unknown",
        "no such image:",
        "failed to resolve reference",
        "no matching manifest",
    ]) {
        Some("Docker could not pull the image. Check the image name, tag and registry access.")
    } else if has(&[
        "invalid mount config",
        "invalid volume specification",
        "bind source path does not exist",
        "mount path must be absolute",
        "error mounting",
    ]) {
        Some("Docker could not mount a volume. Check the source path, target path and permissions.")
    } else if has(&[
        "health check failed",
        "failed health check",
        "healthcheck failed",
        "unhealthy container",
    ]) || (line.contains("container ") && line.contains(" is unhealthy"))
    {
        Some(
            "A container failed its health check. Check the container logs and health check settings.",
        )
    } else if has(&[
        "insufficient resources",
        "insufficient memory",
        "insufficient cpu",
        "no suitable node (insufficient",
    ]) {
        Some(
            "Docker has insufficient resources. Check available CPU and memory against the workload requirements.",
        )
    } else {
        None
    }
}

pub fn explain_failure(detail: String) -> String {
    workload_failure(&detail)
        .map(str::to_owned)
        .unwrap_or(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_failures_use_fixed_messages_and_unknown_errors_are_preserved_for_public_output() {
        for (detail, expected) in [
            (
                "Bind for 0.0.0.0:8085 failed: port is already allocated",
                "port",
            ),
            (
                "port '8085' is already in use by service 'web' as an ingress port",
                "port",
            ),
            (
                "failed to bind host port 127.0.0.1:8085/tcp: address already in use",
                "port",
            ),
            (
                "Conflict. The container name /web is already in use",
                "name",
            ),
            ("pull access denied for web", "image"),
            ("invalid mount config for type bind", "volume"),
            (
                "dependency failed to start: container web is unhealthy",
                "health check",
            ),
            (
                "no suitable node (insufficient resources on 1 node)",
                "resources",
            ),
        ] {
            let message = workload_failure(&format!("{detail} private-sentinel")).unwrap();
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("private-sentinel"));
        }
        assert_eq!(workload_failure("unknown private-sentinel"), None);
        assert_eq!(
            explain_failure("network not found".into()),
            "network not found"
        );
    }
}
