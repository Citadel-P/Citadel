//! Run a TLS fixture without changing other tests' process-wide environment.
pub fn rerun_without_pg_tls() -> bool {
    let keys = ["PGSSLMODE", "PGSSLROOTCERT", "PGSSLCERT", "PGSSLKEY"];
    if keys.iter().all(|key| std::env::var_os(key).is_none()) {
        return false;
    }

    let thread = std::thread::current();
    let name = thread.name().expect("named test thread");
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    for key in keys {
        command.env_remove(key);
    }
    let output = command
        .args(["--exact", name, "--include-ignored"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains(name),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    true
}
