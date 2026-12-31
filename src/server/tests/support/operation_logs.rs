// The response may finish while the job's final log batch is still committing.
pub async fn wait_for_terminal(pool: &sqlx::PgPool, attempt: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM operationlogs WHERE operationid=$1 AND kind='terminal'",
            )
            .bind(attempt)
            .fetch_one(pool)
            .await
            .unwrap();
            if count != 0 {
                assert_eq!(count, 1);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("terminal log must be persisted");
}
