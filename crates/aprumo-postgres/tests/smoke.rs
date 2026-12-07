//! Smoke test: the test Postgres server is reachable and is version 17 or later.

use std::env;

const URL_VAR: &str = "APRUMO_TEST_DATABASE_URL";
const MIN_SERVER_VERSION_NUM: i32 = 170_000;

#[test]
fn connects_to_postgres_17() -> Result<(), Box<dyn std::error::Error>> {
    let url = env::var(URL_VAR).map_err(|_| format!("{URL_VAR} is not set; see the crate docs"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls).await?;
        let driver = tokio::spawn(connection);
        let row = client
            .query_one("SELECT current_setting('server_version_num')::int", &[])
            .await?;
        let version: i32 = row.get(0);
        assert!(
            version >= MIN_SERVER_VERSION_NUM,
            "server_version_num = {version}"
        );
        drop(client);
        driver.await??;
        Ok(())
    })
}
