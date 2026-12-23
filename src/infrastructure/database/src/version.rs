use crate::MigrationError;
use citadel_primitives::postgres::require_supported;
use sqlx::{Connection, PgConnection};
use std::{io::ErrorKind, time::Duration};
use tokio::time::{sleep, timeout};

const LIMIT: Duration = Duration::from_secs(5);
const STARTUP_RETRY: Duration = Duration::from_millis(250);

/// Docker can start Core before PostgreSQL on host reboot. Share one connection
/// deadline across retries and keep the version check outside the retry loop.
pub async fn admit_database_at_startup(url: &str) -> Result<u32, MigrationError> {
    let options = crate::connection_options(url)
        .map_err(|_| MigrationError::Version("Invalid PostgreSQL connection settings.".into()))?;
    let mut connection = timeout(LIMIT, async {
        loop {
            match PgConnection::connect_with(&options).await {
                Ok(connection) => return Ok(connection),
                Err(error) if starting_up(&error) => sleep(STARTUP_RETRY).await,
                Err(_) => {
                    return Err(MigrationError::Version(
                        "Cannot connect to PostgreSQL. Check connection settings, credentials and TLS.".into(),
                    ));
                }
            }
        }
    })
    .await
    .map_err(|_| MigrationError::Version(format!(
        "PostgreSQL connection timed out after {} seconds. Check database readiness and connectivity.",
        LIMIT.as_secs()
    )))??;
    server_version(&mut connection).await
}

fn starting_up(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Io(error) => error.kind() == ErrorKind::ConnectionRefused,
        // PostgreSQL cannot_connect_now, including startup and recovery.
        sqlx::Error::Database(error) => error.code().as_deref() == Some("57P03"),
        _ => false,
    }
}

pub async fn admit_database(url: &str) -> Result<u32, MigrationError> {
    let options = crate::connection_options(url).map_err(|_| unavailable())?;
    let mut connection = timeout(LIMIT, PgConnection::connect_with(&options))
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    server_version(&mut connection).await
}

pub async fn server_version(connection: &mut PgConnection) -> Result<u32, MigrationError> {
    let raw: String = timeout(
        LIMIT,
        sqlx::query_scalar("SHOW server_version_num").fetch_one(connection),
    )
    .await
    .map_err(|_| unavailable())?
    .map_err(|_| unavailable())?;
    require_supported(raw.parse().map_err(|_| unavailable())?).map_err(MigrationError::Version)
}

fn unavailable() -> MigrationError {
    MigrationError::Version(
        "Cannot verify the connected PostgreSQL version. Citadel requires PostgreSQL 19.x.".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn startup_retries_a_starting_database_but_stops_on_authentication_failure() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "postgres://user:private@{}/db?sslmode=disable",
            listener.local_addr().unwrap()
        );
        let postgres = async {
            for code in ["57P03", "28P01"] {
                let (mut socket, _) = listener.accept().await.unwrap();
                // Consume the startup packet and reply with a PostgreSQL ErrorResponse.
                let len = socket.read_u32().await.unwrap();
                assert!((8..=10_000).contains(&len));
                socket
                    .read_exact(&mut vec![0; len as usize - 4])
                    .await
                    .unwrap();
                let fields = format!("SFATAL\0C{code}\0Mprivate server details\0\0");
                socket.write_u8(b'E').await.unwrap();
                socket.write_u32(fields.len() as u32 + 4).await.unwrap();
                socket.write_all(fields.as_bytes()).await.unwrap();
            }
        };
        let error = timeout(Duration::from_secs(3), async {
            let ((), result) = tokio::join!(postgres, admit_database_at_startup(&url));
            result.unwrap_err().to_string()
        })
        .await
        .unwrap();
        assert!(error.contains("Cannot connect to PostgreSQL"));
        assert!(!error.contains("private"));
    }
}
