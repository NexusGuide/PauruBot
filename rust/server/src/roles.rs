//! Grant the configured runtime login data access without ownership or schema writes.
use sqlx::{PgConnection, postgres::PgConnectOptions};
use std::error::Error;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(super) fn check_endpoints(owner: &str, runtime: &str) -> Result<()> {
    let a = owner
        .parse::<PgConnectOptions>()
        .map_err(|_| "invalid owner URL")?;
    let b = runtime
        .parse::<PgConnectOptions>()
        .map_err(|_| "invalid runtime URL")?;
    if a.get_database().is_none()
        || a.get_database() != b.get_database()
        || a.get_port() != b.get_port()
        || a.get_host() != b.get_host()
        || a.get_socket() != b.get_socket()
        || a.get_options() != b.get_options()
    {
        return Err("owner and runtime must target the same database and schema".into());
    }
    Ok(())
}

pub(super) async fn grant(db: &mut PgConnection, runtime: &str) -> Result<()> {
    let opts = runtime
        .parse::<PgConnectOptions>()
        .map_err(|_| "invalid runtime URL")?;
    let name = opts.get_username();
    if name.is_empty() || name.len() > 63 || name.starts_with("pg_") {
        return Err("invalid runtime role".into());
    }
    let (owner,schema,database,role):(String,String,String,String)=sqlx::query_as("SELECT current_user::text,quote_ident(current_schema()),quote_ident(current_database()),quote_ident($1)").bind(name).fetch_one(&mut *db).await?;
    if owner == name {
        return Ok(());
    }
    let safe:Option<bool>=sqlx::query_scalar("SELECT NOT (rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls OR EXISTS(SELECT FROM pg_auth_members WHERE member=r.oid) OR EXISTS(SELECT FROM pg_class WHERE relowner=r.oid AND relnamespace=current_schema()::regnamespace) OR EXISTS(SELECT FROM pg_namespace WHERE nspowner=r.oid AND nspname=current_schema())) FROM pg_roles r WHERE rolname=$1").bind(name).fetch_optional(&mut *db).await?;
    if safe == Some(false) {
        return Err("runtime login already owns objects or has elevated privileges".into());
    }
    let url = reqwest::Url::parse(runtime).map_err(|_| "invalid runtime URL")?;
    if safe.is_none() {
        sqlx::raw_sql(&format!("CREATE ROLE {role} LOGIN"))
            .execute(&mut *db)
            .await?;
    }
    if let Some(password) = url.password().filter(|v| !v.is_empty()) {
        let encoded = format!("p={}", password.replace('+', "%2B").replace('&', "%26"));
        let secret = form_urlencoded::parse(encoded.as_bytes())
            .next()
            .ok_or("invalid password")?
            .1
            .into_owned();
        let statement: String = sqlx::query_scalar(
            "SELECT format('ALTER ROLE %I WITH LOGIN PASSWORD %L',$1::text,$2::text)",
        )
        .bind(name)
        .bind(secret)
        .fetch_one(&mut *db)
        .await
        .map_err(|_| "cannot prepare runtime login")?;
        sqlx::raw_sql(&statement)
            .execute(&mut *db)
            .await
            .map_err(|_| "cannot configure runtime login")?;
    } else if safe.is_some() {
        sqlx::raw_sql(&format!("ALTER ROLE {role} LOGIN"))
            .execute(&mut *db)
            .await?;
    }
    sqlx::raw_sql(&format!("GRANT CONNECT ON DATABASE {database} TO {role};
        REVOKE CREATE ON SCHEMA {schema} FROM PUBLIC;
        REVOKE CREATE ON SCHEMA {schema} FROM {role};
        GRANT USAGE ON SCHEMA {schema} TO {role};
        GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA {schema} TO {role};
        REVOKE TRUNCATE ON ALL TABLES IN SCHEMA {schema} FROM {role};
        GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA {schema} TO {role};
        ALTER DEFAULT PRIVILEGES IN SCHEMA {schema} GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO {role};
        ALTER DEFAULT PRIVILEGES IN SCHEMA {schema} GRANT USAGE, SELECT ON SEQUENCES TO {role};
        REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON {schema}.alembic_version FROM {role}")).execute(&mut *db).await?;
    let unsafe_grants:bool=sqlx::query_scalar("SELECT has_schema_privilege($1::text,current_schema(),'CREATE') OR has_table_privilege($1::text,'alembic_version','INSERT,UPDATE,DELETE,TRUNCATE')").bind(name).fetch_one(db).await?;
    if unsafe_grants {
        return Err("runtime still has schema write access".into());
    }
    Ok(())
}
