use citadel_docker::client::{DockerClient, DockerExecEvent};
use citadel_docker_api::models::ExecConfig;
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

pub async fn check(docker: &DockerClient, id: &str, script: &str) {
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let mut stream = docker
        .execute_binary(
            id,
            ExecConfig {
                cmd: Some(vec!["sh".into(), "-ec".into(), script.into()]),
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                tty: Some(false),
                ..Default::default()
            },
            &cancel,
        )
        .await
        .unwrap();
    while let Some(event) = stream.next().await {
        if let DockerExecEvent::Exit(code) = event.unwrap() {
            assert_eq!(code, 0, "container check failed: {script}");
            return;
        }
    }
    panic!("container check ended without an exit code");
}

pub async fn volume_user(pool: &sqlx::PgPool, platform: uuid::Uuid) -> uuid::Uuid {
    use citadel_primitives::{ResourceType, SpecificPermission};
    let actor = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(actor)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(gen_random_uuid(),$1,1,$2,$3,0),(gen_random_uuid(),$1,2,$2,$4,$5)")
        .bind(actor).bind(platform).bind(ResourceType::Platform as i32)
        .bind(ResourceType::Volume as i32).bind(SpecificPermission::Download as i32)
        .execute(pool).await.unwrap();
    actor
}
