//! Read-only SQL execution for the workbench. Every dialect is guarded twice:
//! a single-statement read-only check before connecting and, where the server
//! supports it, a read-only transaction around the query. When the resource
//! leaves the dialect on `auto`, the node probes the server and then uses that
//! dialect's concrete sqlx driver, so column types stay typed instead of going
//! through sqlx's lossy `Any` driver.

use crate::{read_response_limited, ResourceConfig, MAX_TRANSFER_BYTES};
use base64::Engine;
use chrono::Duration as ChronoDuration;
use futures_util::TryStreamExt;
use serde_json::{json, Value};
use sqlx::mysql::MySqlConnectOptions;
use sqlx::postgres::PgConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::types::chrono::{DateTime, NaiveDate, Utc};
use sqlx::types::{Json, Uuid};
use sqlx::{
    Column, ConnectOptions, Database, Decode, Executor, Row, Type, TypeInfo, Value as SqlValue,
    ValueRef,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const MAX_ROWS: usize = 500;
const PROBE_TIMEOUT: Duration = Duration::from_millis(600);

/// Strips SQL comments and quoted strings so the statement guard cannot be
/// fooled by a semicolon or keyword inside a literal. Returns the bare text.
fn strip_literals_and_comments(sql: &str) -> String {
    let mut output = String::new();
    let mut chars = sql.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        if let Some(active) = quote {
            if ch == active {
                if chars.peek() == Some(&active) {
                    chars.next();
                } else {
                    quote = None;
                }
            }
            output.push(' ');
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                output.push(' ');
            }
            '-' if chars.peek() == Some(&'-') => {
                chars.next();
                for next in chars.by_ref() {
                    if next == '\n' {
                        output.push('\n');
                        break;
                    }
                }
            }
            '#' => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        output.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = '\0';
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
                output.push(' ');
            }
            _ => output.push(ch),
        }
    }
    output
}

fn sql_keywords(sql: &str) -> Vec<String> {
    sql.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_uppercase)
        .collect()
}

pub fn is_read_only_sql(sql: &str) -> bool {
    let bare = strip_literals_and_comments(sql);
    let trimmed = bare.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() || trimmed.contains(';') {
        return false;
    }
    let tokens = sql_keywords(trimmed);
    let Some(first) = tokens.first() else {
        return false;
    };
    if !matches!(
        first.as_str(),
        "SELECT" | "SHOW" | "EXPLAIN" | "DESCRIBE" | "DESC" | "WITH"
    ) {
        return false;
    }
    if matches!(first.as_str(), "SHOW" | "DESCRIBE" | "DESC") {
        return true;
    }
    const FORBIDDEN: &[&str] = &[
        "INSERT", "UPDATE", "DELETE", "MERGE", "CREATE", "DROP", "ALTER", "TRUNCATE", "GRANT",
        "REVOKE", "REPLACE", "CALL", "COPY", "VACUUM", "ATTACH", "DETACH", "INTO",
    ];
    !tokens
        .iter()
        .any(|token| FORBIDDEN.contains(&token.as_str()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialect {
    MySql,
    Postgres,
    Sqlite,
    ClickHouse,
    Mssql,
}

fn host_for_url(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

fn looks_like_sqlite_path(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('/') || trimmed.starts_with("./") || trimmed.starts_with("~/") {
        return true;
    }
    let lower = trimmed.to_lowercase();
    lower.ends_with(".db") || lower.ends_with(".sqlite") || lower.ends_with(".sqlite3")
}

fn sqlite_header(path: &str) -> bool {
    match std::fs::File::open(path) {
        Ok(mut file) => {
            let mut header = [0u8; 16];
            std::io::Read::read_exact(&mut file, &mut header).is_ok()
                && &header == b"SQLite format 3\0"
        }
        Err(_) => false,
    }
}

async fn probe_mysql(host: &str, port: u16) -> bool {
    let Ok(Ok(mut stream)) = timeout(PROBE_TIMEOUT, TcpStream::connect((host, port))).await else {
        return false;
    };
    let mut buffer = [0u8; 64];
    matches!(
        timeout(PROBE_TIMEOUT, stream.read(&mut buffer)).await,
        Ok(Ok(read))
            if read >= 5
                && buffer.get(3) == Some(&0)
                && buffer.get(4) == Some(&10)
    )
}

async fn probe_postgres(host: &str, port: u16) -> bool {
    let Ok(Ok(mut stream)) = timeout(PROBE_TIMEOUT, TcpStream::connect((host, port))).await else {
        return false;
    };
    // PostgreSQL SSLRequest: length 8, code 80877103.
    let request = [0u8, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f];
    let mut reply = [0u8; 1];
    stream.write_all(&request).await.is_ok()
        && matches!(
            timeout(PROBE_TIMEOUT, stream.read_exact(&mut reply)).await,
            Ok(Ok(_)) if matches!(reply.first(), Some(b'S' | b'N'))
        )
}

async fn probe_mssql(host: &str, port: u16) -> bool {
    let Ok(Ok(mut stream)) = timeout(PROBE_TIMEOUT, TcpStream::connect((host, port))).await else {
        return false;
    };
    // Minimal TDS PRELOGIN option table: VERSION, ENCRYPTION, terminator.
    let payload: [u8; 18] = [
        0x00, 0x00, 0x0b, 0x00, 0x06, 0x01, 0x00, 0x11, 0x00, 0x01, 0xff, 0, 0, 0, 0, 0, 0, 0,
    ];
    let length = (payload.len() + 8) as u16;
    let mut packet = vec![0x12, 0x01];
    packet.extend_from_slice(&length.to_be_bytes());
    packet.extend_from_slice(&[0x00, 0x00, 0x01, 0x00]);
    packet.extend_from_slice(&payload);
    let mut header = [0u8; 8];
    stream.write_all(&packet).await.is_ok()
        && matches!(
            timeout(PROBE_TIMEOUT, stream.read_exact(&mut header)).await,
            Ok(Ok(_)) if header.first() == Some(&0x04)
        )
}

async fn clickhouse_ping(endpoint: &str) -> bool {
    let request = reqwest::Client::new()
        .get(format!("{}/ping", endpoint.trim_end_matches('/')))
        .timeout(PROBE_TIMEOUT);
    match request.send().await {
        Ok(response) if response.status().is_success() => response
            .text()
            .await
            .map(|body| body.trim() == "Ok.")
            .unwrap_or(false),
        _ => false,
    }
}

async fn probe_clickhouse(host: &str, port: u16) -> bool {
    clickhouse_ping(&format!("http://{}:{port}", host_for_url(host))).await
}

async fn probe_dialect(host: &str, port: u16, dialect: Dialect) -> bool {
    match dialect {
        Dialect::MySql => probe_mysql(host, port).await,
        Dialect::Postgres => probe_postgres(host, port).await,
        Dialect::Sqlite => false,
        Dialect::ClickHouse => probe_clickhouse(host, port).await,
        Dialect::Mssql => probe_mssql(host, port).await,
    }
}

const PORT_HINTS: &[(u16, Dialect)] = &[
    (3306, Dialect::MySql),
    (5432, Dialect::Postgres),
    (1433, Dialect::Mssql),
    (8123, Dialect::ClickHouse),
];

async fn detect_on_port(host: &str, port: u16) -> Option<Dialect> {
    let hinted: Vec<Dialect> = PORT_HINTS
        .iter()
        .find(|(candidate, _)| *candidate == port)
        .map(|(_, dialect)| *dialect)
        .into_iter()
        .collect();
    let candidates = if hinted.is_empty() {
        vec![
            Dialect::MySql,
            Dialect::Postgres,
            Dialect::Mssql,
            Dialect::ClickHouse,
        ]
    } else {
        hinted
    };
    for dialect in candidates {
        if probe_dialect(host, port, dialect).await {
            return Some(dialect);
        }
    }
    None
}

async fn detect_dialect(host: &str, config: &ResourceConfig) -> Result<Dialect, String> {
    let path = config.path.trim();
    if !path.is_empty() || sqlite_header(host) {
        return Ok(Dialect::Sqlite);
    }
    let host = host.trim();
    if config.endpoint.trim().starts_with("http") {
        if clickhouse_ping(config.endpoint.trim()).await {
            return Ok(Dialect::ClickHouse);
        }
        return Err("无法识别 SQL 方言：ClickHouse 地址无响应".to_string());
    }
    if host.is_empty() {
        let database = config.database.trim();
        if database.is_empty() {
            return Err("自动识别 SQL 方言需要填写地址或 SQLite 路径".to_string());
        }
        return Ok(Dialect::Sqlite);
    }
    if looks_like_sqlite_path(host) {
        return Ok(Dialect::Sqlite);
    }
    let ports: Vec<u16> = match config.port {
        Some(port) => vec![port],
        None => vec![3306, 5432, 1433, 8123],
    };
    for port in ports {
        if let Some(dialect) = detect_on_port(host, port).await {
            return Ok(dialect);
        }
    }
    Err("无法自动识别 SQL 方言，请手动选择方言".to_string())
}

async fn resolve_dialect(host: &str, config: &ResourceConfig) -> Result<Dialect, String> {
    match config.dialect.trim().to_lowercase().as_str() {
        "mysql" | "mariadb" => Ok(Dialect::MySql),
        "postgres" | "postgresql" => Ok(Dialect::Postgres),
        "sqlite" => Ok(Dialect::Sqlite),
        "clickhouse" => Ok(Dialect::ClickHouse),
        "mssql" => Ok(Dialect::Mssql),
        "" | "auto" => detect_dialect(host, config).await,
        other => Err(format!("不支持的 SQL 方言: {other}")),
    }
}

fn numeric_from_text(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.'))
    {
        return None;
    }
    Some(json!(trimmed))
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let first = *bytes.get(offset)?;
    let second = *bytes.get(offset + 1)?;
    Some(u16::from_be_bytes([first, second]))
}

fn numeric_from_pg_binary(bytes: &[u8]) -> Option<Value> {
    let ndigits = read_u16(bytes, 0)? as i16;
    let weight = read_u16(bytes, 2)? as i16;
    let sign = read_u16(bytes, 4)?;
    let dscale = read_u16(bytes, 6)? as i16;
    if ndigits < 0 || dscale < 0 {
        return None;
    }
    let digits: Vec<u16> = (0..ndigits as usize)
        .map(|index| read_u16(bytes, 8 + index * 2))
        .collect::<Option<Vec<_>>>()?;
    if sign == 0xC000 {
        return Some(json!("NaN"));
    }
    if sign == 0xD000 {
        return Some(json!("Infinity"));
    }
    if sign == 0xF000 {
        return Some(json!("-Infinity"));
    }
    if sign != 0 && sign != 0x4000 {
        return None;
    }
    let mut integer = String::new();
    let mut position = weight;
    while position >= 0 {
        let index = (weight - position) as usize;
        let digit = digits.get(index).copied().unwrap_or(0);
        if integer.is_empty() {
            if digit != 0 {
                integer.push_str(&digit.to_string());
            }
        } else {
            integer.push_str(&format!("{digit:04}"));
        }
        position -= 1;
    }
    if integer.is_empty() {
        integer.push('0');
    }
    let mut fraction = String::new();
    let fraction_groups = (dscale as usize).div_ceil(4);
    for group in 1..=fraction_groups {
        let index = i32::from(weight) + group as i32;
        let digit = if index >= 0 && (index as usize) < digits.len() {
            digits.get(index as usize).copied().unwrap_or(0)
        } else {
            0
        };
        fraction.push_str(&format!("{digit:04}"));
    }
    fraction.truncate(dscale as usize);
    let mut result = integer;
    if !fraction.is_empty() {
        result.push('.');
        result.push_str(&fraction);
    }
    if sign == 0x4000 {
        result.insert(0, '-');
    }
    Some(json!(result))
}

fn numeric_value(bytes: Vec<u8>) -> Option<Value> {
    if let Ok(text) = std::str::from_utf8(&bytes) {
        if let Some(value) = numeric_from_text(text) {
            return Some(value);
        }
    }
    numeric_from_pg_binary(&bytes)
}

fn clickhouse_query(sql: &str) -> String {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    let tokens = sql_keywords(&strip_literals_and_comments(trimmed));
    let has_format = tokens
        .get(tokens.len().saturating_sub(2))
        .is_some_and(|token| tokens.len() >= 2 && *token == "FORMAT");
    if has_format {
        trimmed.to_string()
    } else {
        format!("{trimmed} FORMAT JSON")
    }
}

fn value_at<DB>(row: &DB::Row, index: usize) -> Value
where
    DB: Database,
    DB::Row: Row<Database = DB>,
    usize: sqlx::ColumnIndex<DB::Row>,
    for<'r> i64: Decode<'r, DB> + Type<DB>,
    for<'r> f64: Decode<'r, DB> + Type<DB>,
    for<'r> bool: Decode<'r, DB> + Type<DB>,
    for<'r> String: Decode<'r, DB> + Type<DB>,
    for<'r> Vec<u8>: Decode<'r, DB> + Type<DB>,
    for<'r> Json<Value>: Decode<'r, DB> + Type<DB>,
    for<'r> DateTime<Utc>: Decode<'r, DB> + Type<DB>,
    for<'r> Uuid: Decode<'r, DB> + Type<DB>,
{
    if row.try_get_raw(index).is_ok_and(|raw| raw.is_null()) {
        return Value::Null;
    }
    let boolean = row
        .try_get_raw(index)
        .is_ok_and(|raw| matches!(raw.type_info().name(), "BOOL" | "BOOLEAN"));
    if boolean {
        return row
            .try_get::<bool, _>(index)
            .map_or_else(|_| Value::Null, Value::from);
    }
    if let Ok(value) = row.try_get::<i64, _>(index) {
        return json!(value);
    }
    if let Ok(value) = row.try_get::<f64, _>(index) {
        return json!(value);
    }
    if let Ok(value) = row.try_get::<DateTime<Utc>, _>(index) {
        return json!(value.to_rfc3339());
    }
    if let Ok(value) = row.try_get::<Json<Value>, _>(index) {
        return value.0;
    }
    if let Ok(value) = row.try_get::<String, _>(index) {
        return json!(value);
    }
    if let Ok(value) = row.try_get::<Uuid, _>(index) {
        return json!(value.to_string());
    }
    let numeric_raw = row.try_get_raw(index).ok().filter(|raw| {
        matches!(
            raw.type_info().name().to_ascii_uppercase().as_str(),
            "NUMERIC" | "DECIMAL"
        )
    });
    if let Some(raw) = numeric_raw {
        let bytes = raw
            .to_owned()
            .try_decode_unchecked::<Vec<u8>>()
            .unwrap_or_default();
        let fallback = json!(base64::engine::general_purpose::STANDARD.encode(&bytes));
        return numeric_value(bytes).unwrap_or(fallback);
    }
    row.try_get::<Vec<u8>, _>(index)
        .map(|value| json!(base64::engine::general_purpose::STANDARD.encode(value)))
        .unwrap_or(Value::Null)
}

fn rows_to_json<DB>(rows: &[DB::Row], columns: Vec<String>, truncated: bool) -> Value
where
    DB: Database,
    DB::Row: Row<Database = DB>,
    usize: sqlx::ColumnIndex<DB::Row>,
    for<'r> i64: Decode<'r, DB> + Type<DB>,
    for<'r> f64: Decode<'r, DB> + Type<DB>,
    for<'r> bool: Decode<'r, DB> + Type<DB>,
    for<'r> String: Decode<'r, DB> + Type<DB>,
    for<'r> Vec<u8>: Decode<'r, DB> + Type<DB>,
    for<'r> Json<Value>: Decode<'r, DB> + Type<DB>,
    for<'r> DateTime<Utc>: Decode<'r, DB> + Type<DB>,
    for<'r> Uuid: Decode<'r, DB> + Type<DB>,
{
    let data: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| {
            (0..row.len())
                .map(|index| value_at::<DB>(row, index))
                .collect()
        })
        .collect();
    json!({
        "columns": columns,
        "rows": data,
        "affected_rows": 0,
        "truncated": truncated,
    })
}

async fn query_readonly<DB>(
    connection: Result<DB::Connection, sqlx::Error>,
    label: &str,
    begin: Option<&str>,
    rollback: Option<&str>,
    sql: &str,
) -> Result<Value, String>
where
    DB: Database,
    for<'c> &'c mut DB::Connection: Executor<'c, Database = DB>,
    for<'q> DB::Arguments<'q>: sqlx::IntoArguments<'q, DB>,
    DB::Row: Row<Database = DB>,
    usize: sqlx::ColumnIndex<DB::Row>,
    for<'r> i64: Decode<'r, DB> + Type<DB>,
    for<'r> f64: Decode<'r, DB> + Type<DB>,
    for<'r> bool: Decode<'r, DB> + Type<DB>,
    for<'r> String: Decode<'r, DB> + Type<DB>,
    for<'r> Vec<u8>: Decode<'r, DB> + Type<DB>,
    for<'r> Json<Value>: Decode<'r, DB> + Type<DB>,
    for<'r> DateTime<Utc>: Decode<'r, DB> + Type<DB>,
    for<'r> Uuid: Decode<'r, DB> + Type<DB>,
{
    let mut connection = connection.map_err(|error| format!("{label} 连接失败: {error}"))?;
    if let Some(statement) = begin {
        sqlx::query(statement)
            .execute(&mut connection)
            .await
            .map_err(|error| format!("{label} 开启只读模式失败: {error}"))?;
    }
    let mut rows: Vec<DB::Row> = Vec::new();
    let mut truncated = false;
    let mut stream = sqlx::query(sql).fetch(&mut connection);
    while let Some(row) = stream
        .try_next()
        .await
        .map_err(|error| format!("{label} 查询失败: {error}"))?
    {
        if rows.len() >= MAX_ROWS {
            truncated = true;
            break;
        }
        rows.push(row);
    }
    drop(stream);
    if let Some(statement) = rollback {
        sqlx::query(statement)
            .execute(&mut connection)
            .await
            .map_err(|error| format!("{label} 结束只读事务失败: {error}"))?;
    }
    let columns = if let Some(row) = rows.first() {
        row.columns()
            .iter()
            .map(|column| column.name().to_string())
            .collect()
    } else {
        connection
            .describe(sql)
            .await
            .map(|described| {
                described
                    .columns()
                    .iter()
                    .map(|column| column.name().to_string())
                    .collect()
            })
            .unwrap_or_default()
    };
    let value = rows_to_json::<DB>(&rows, columns, truncated);
    let serialized =
        serde_json::to_vec(&value).map_err(|error| format!("{label} 结果序列化失败: {error}"))?;
    ensure_document_limit(serialized.len())?;
    Ok(value)
}

pub async fn execute(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    credential: &str,
    sql: &str,
) -> Result<Value, String> {
    if !is_read_only_sql(sql) {
        return Err("SQL 只读模式拒绝写语句或多语句".to_string());
    }
    let dialect = resolve_dialect(host, config).await?;
    match dialect {
        Dialect::MySql => execute_mysql(host, config, username, credential, sql).await,
        Dialect::Postgres => execute_postgres(host, config, username, credential, sql).await,
        Dialect::Sqlite => execute_sqlite(host, config, sql).await,
        Dialect::ClickHouse => execute_clickhouse(host, config, username, credential, sql).await,
        Dialect::Mssql => execute_mssql(host, config, username, credential, sql).await,
    }
}

async fn execute_mysql(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    credential: &str,
    sql: &str,
) -> Result<Value, String> {
    let mut options = MySqlConnectOptions::new()
        .host(host)
        .port(config.port_or(3306));
    if !username.is_empty() {
        options = options.username(username);
    }
    if !credential.is_empty() {
        options = options.password(credential);
    }
    if !config.database.trim().is_empty() {
        options = options.database(config.database.trim());
    }
    let connection = options.connect().await;
    query_readonly::<sqlx::MySql>(
        connection,
        "MySQL",
        Some("START TRANSACTION READ ONLY"),
        Some("ROLLBACK"),
        sql,
    )
    .await
}

async fn execute_postgres(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    credential: &str,
    sql: &str,
) -> Result<Value, String> {
    let mut options = PgConnectOptions::new()
        .host(host)
        .port(config.port_or(5432));
    if !username.is_empty() {
        options = options.username(username);
    }
    if !credential.is_empty() {
        options = options.password(credential);
    }
    if !config.database.trim().is_empty() {
        options = options.database(config.database.trim());
    }
    let connection = options.connect().await;
    query_readonly::<sqlx::Postgres>(
        connection,
        "PostgreSQL",
        Some("BEGIN READ ONLY"),
        Some("ROLLBACK"),
        sql,
    )
    .await
}

async fn execute_sqlite(host: &str, config: &ResourceConfig, sql: &str) -> Result<Value, String> {
    let path = if !config.path.trim().is_empty() {
        config.path.trim()
    } else if !host.trim().is_empty() && looks_like_sqlite_path(host) {
        host.trim()
    } else {
        config.database.trim()
    };
    if path.is_empty() {
        return Err("SQLite 需要配置文件路径".to_string());
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .create_if_missing(false);
    let connection = options.connect().await;
    query_readonly::<sqlx::Sqlite>(
        connection,
        "SQLite",
        Some("PRAGMA query_only = ON"),
        None,
        sql,
    )
    .await
}

async fn execute_clickhouse(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    credential: &str,
    sql: &str,
) -> Result<Value, String> {
    let endpoint = if config.endpoint.trim().is_empty() {
        format!("http://{host}:{}", config.port_or(8123))
    } else {
        config.endpoint.trim().trim_end_matches('/').to_string()
    };
    let query = clickhouse_query(sql);
    let client = reqwest::Client::new();
    let mut request = client.post(&endpoint).query(&[("readonly", "1")]);
    if !config.database.trim().is_empty() {
        request = request.query(&[("database", config.database.trim())]);
    }
    if !username.is_empty() {
        request = request.basic_auth(username, Some(credential));
    }
    let response = request
        .body(query)
        .send()
        .await
        .map_err(|error| format!("ClickHouse 请求失败: {error}"))?;
    let status = response.status();
    let body = read_response_limited(response, "ClickHouse").await?;
    let body =
        String::from_utf8(body).map_err(|_| "ClickHouse 响应不是有效的 UTF-8".to_string())?;
    if !status.is_success() {
        return Err(format!("ClickHouse 查询失败: {status} {body}"));
    }
    let parsed: Value =
        serde_json::from_str(&body).map_err(|error| format!("ClickHouse 响应解析失败: {error}"))?;
    if let Some(exception) = parsed.get("exception").and_then(Value::as_str) {
        return Err(format!("ClickHouse 查询失败: {exception}"));
    }
    let columns: Vec<String> = parsed
        .get("meta")
        .and_then(Value::as_array)
        .map(|meta| {
            meta.iter()
                .filter_map(|column| column.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<Vec<Value>> = parsed
        .get("data")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .take(MAX_ROWS)
                .map(|row| {
                    columns
                        .iter()
                        .map(|name| row.get(name).cloned().unwrap_or(Value::Null))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "columns": columns,
        "rows": rows,
        "affected_rows": 0,
        "truncated": rows.len() >= MAX_ROWS,
    }))
}

fn mssql_config(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    credential: &str,
    encryption: tiberius::EncryptionLevel,
) -> tiberius::Config {
    let mut mssql = tiberius::Config::new();
    mssql.host(host);
    mssql.port(config.port_or(1433));
    if !config.database.trim().is_empty() {
        mssql.database(config.database.trim());
    }
    mssql.authentication(tiberius::AuthMethod::sql_server(username, credential));
    mssql.trust_cert();
    mssql.encryption(encryption);
    mssql
}

fn mssql_numeric(value: tiberius::numeric::Numeric) -> String {
    let scale = value.scale();
    if scale == 0 {
        return value.value().to_string();
    }
    let factor = 10i128.pow(u32::from(scale));
    let absolute = value.value().abs();
    let integer = absolute / factor;
    let fraction = absolute % factor;
    let sign = if value.value() < 0 { "-" } else { "" };
    format!("{sign}{integer}.{fraction:0width$}", width = scale as usize)
}

fn mssql_datetime(days: i32, fragments: u32) -> Option<String> {
    let base = NaiveDate::from_ymd_opt(1900, 1, 1)?;
    let date = base.checked_add_signed(ChronoDuration::days(i64::from(days)))?;
    let seconds = fragments / 300;
    let nanos = (fragments % 300) * (1_000_000_000 / 300);
    let time = date.and_hms_nano_opt(0, 0, seconds, nanos)?;
    Some(time.and_utc().to_rfc3339())
}

fn mssql_value(column: tiberius::ColumnData<'_>) -> Value {
    match column {
        tiberius::ColumnData::U8(Some(value)) => json!(value),
        tiberius::ColumnData::I16(Some(value)) => json!(value),
        tiberius::ColumnData::I32(Some(value)) => json!(value),
        tiberius::ColumnData::I64(Some(value)) => json!(value),
        tiberius::ColumnData::F32(Some(value)) => json!(value),
        tiberius::ColumnData::F64(Some(value)) => json!(value),
        tiberius::ColumnData::Bit(Some(value)) => json!(value),
        tiberius::ColumnData::String(Some(value)) => json!(value.into_owned()),
        tiberius::ColumnData::Guid(Some(value)) => json!(value.to_string()),
        tiberius::ColumnData::Binary(Some(value)) => {
            json!(base64::engine::general_purpose::STANDARD.encode(value.as_ref()))
        }
        tiberius::ColumnData::Numeric(Some(value)) => json!(mssql_numeric(value)),
        tiberius::ColumnData::DateTime(Some(value)) => {
            mssql_datetime(value.days(), value.seconds_fragments()).map_or(Value::Null, Value::from)
        }
        tiberius::ColumnData::SmallDateTime(Some(value)) => mssql_datetime(
            i32::from(value.days()),
            u32::from(value.seconds_fragments()),
        )
        .map_or(Value::Null, Value::from),
        tiberius::ColumnData::Xml(Some(value)) => json!(value.into_owned().into_string()),
        _ => Value::Null,
    }
}

async fn execute_mssql(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    credential: &str,
    sql: &str,
) -> Result<Value, String> {
    execute_mssql_with_encryption(
        host,
        config,
        username,
        credential,
        sql,
        tiberius::EncryptionLevel::Required,
    )
    .await
}

async fn execute_mssql_with_encryption(
    host: &str,
    config: &ResourceConfig,
    username: &str,
    credential: &str,
    sql: &str,
    encryption: tiberius::EncryptionLevel,
) -> Result<Value, String> {
    use tiberius::Client;
    use tokio::net::TcpStream;
    use tokio_util::compat::TokioAsyncWriteCompatExt;

    let mssql = mssql_config(host, config, username, credential, encryption);
    let tcp = TcpStream::connect(mssql.get_addr())
        .await
        .map_err(|error| format!("MSSQL 连接失败: {error}"))?;
    let mut client = Client::connect(mssql, tcp.compat_write())
        .await
        .map_err(|error| format!("MSSQL 登录失败: {error}"))?;
    let mut stream = client
        .simple_query(sql)
        .await
        .map_err(|error| format!("MSSQL 查询失败: {error}"))?;
    let columns: Vec<String> = stream
        .columns()
        .await
        .ok()
        .flatten()
        .map(|columns| columns.iter().map(|c| c.name().to_string()).collect())
        .unwrap_or_default();
    let mut row_stream = stream.into_row_stream();
    let mut data: Vec<Vec<Value>> = Vec::new();
    while data.len() < MAX_ROWS {
        let Some(row) = row_stream
            .try_next()
            .await
            .map_err(|error| format!("MSSQL 结果读取失败: {error}"))?
        else {
            break;
        };
        data.push(row.into_iter().map(mssql_value).collect());
    }
    let truncated = data.len() >= MAX_ROWS;
    Ok(json!({
        "columns": columns,
        "rows": data,
        "affected_rows": 0,
        "truncated": truncated,
    }))
}

#[allow(dead_code)]
fn ensure_document_limit(bytes: usize) -> Result<(), String> {
    if bytes > MAX_TRANSFER_BYTES {
        Err("结果超过大小上限".to_string())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{closed_address, http_stub, split_host_port, HttpReply};

    fn config(dialect: &str) -> ResourceConfig {
        ResourceConfig {
            dialect: dialect.into(),
            ..Default::default()
        }
    }

    #[test]
    fn literals_and_comments_are_stripped() {
        assert_eq!(
            strip_literals_and_comments("SELECT ';' FROM t"),
            "SELECT     FROM t"
        );
        assert_eq!(
            strip_literals_and_comments("SELECT 'it''s'"),
            "SELECT       "
        );
        assert_eq!(
            strip_literals_and_comments("SELECT 1 -- ;\nFROM t"),
            "SELECT 1 \nFROM t"
        );
        assert_eq!(
            strip_literals_and_comments("SELECT 1 # ;\nFROM t"),
            "SELECT 1 \nFROM t"
        );
        assert_eq!(
            strip_literals_and_comments("SELECT /* ; */ 1"),
            "SELECT   1"
        );
        assert_eq!(
            strip_literals_and_comments("SELECT \"a;b\", `c;d`"),
            "SELECT      ,      "
        );
    }

    #[test]
    fn only_single_read_statements_pass_the_guard() {
        for sql in [
            "SELECT 1",
            "select * from t;",
            "SHOW TABLES",
            "EXPLAIN SELECT 1",
            "DESCRIBE t",
            "DESC t",
        ] {
            assert!(is_read_only_sql(sql), "{sql}");
        }
        for sql in [
            "",
            "   ",
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 1",
            "DELETE FROM t",
            "SELECT 1; DROP TABLE t",
            "-- only a comment",
            "@@@",
        ] {
            assert!(!is_read_only_sql(sql), "{sql}");
        }
        // A semicolon inside a literal is allowed when the statement ends in
        // exactly one trailing semicolon.
        assert!(is_read_only_sql("SELECT ';'"));
    }

    #[test]
    fn read_only_guard_handles_ctes_and_write_forms() {
        assert!(is_read_only_sql("WITH ids AS (SELECT 1) SELECT * FROM ids"));
        assert!(is_read_only_sql(
            "with ids as (select 1) select * from ids;"
        ));
        for sql in [
            "WITH ids AS (SELECT 1) DELETE FROM t WHERE id IN (SELECT * FROM ids)",
            "SELECT * INTO dbo.copy FROM t",
            "WITH ids AS (SELECT 1) INSERT INTO t SELECT * FROM ids",
            "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE",
            "EXPLAIN ANALYZE DELETE FROM t",
        ] {
            assert!(!is_read_only_sql(sql), "{sql}");
        }
    }

    #[test]
    fn clickhouse_query_appends_format_once() {
        assert_eq!(clickhouse_query("SELECT 1"), "SELECT 1 FORMAT JSON");
        assert_eq!(clickhouse_query("SELECT 1;"), "SELECT 1 FORMAT JSON");
        assert_eq!(
            clickhouse_query("SELECT 1 FORMAT JSON"),
            "SELECT 1 FORMAT JSON"
        );
        assert_eq!(
            clickhouse_query("SELECT format FROM t"),
            "SELECT format FROM t FORMAT JSON"
        );
    }

    fn pg_numeric_bytes(
        ndigits: i16,
        weight: i16,
        sign: u16,
        dscale: i16,
        digits: &[u16],
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&ndigits.to_be_bytes());
        bytes.extend_from_slice(&weight.to_be_bytes());
        bytes.extend_from_slice(&sign.to_be_bytes());
        bytes.extend_from_slice(&dscale.to_be_bytes());
        for digit in digits {
            bytes.extend_from_slice(&digit.to_be_bytes());
        }
        bytes
    }

    #[test]
    fn numeric_values_decode_text_and_postgres_binary() {
        assert_eq!(numeric_from_text(" 12.5 "), Some(json!("12.5")));
        assert_eq!(numeric_from_text(""), None);
        assert_eq!(numeric_from_text("12a"), None);
        assert_eq!(numeric_from_text("NaN"), None);

        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(2, 0, 0, 2, &[123, 4500])),
            Some(json!("123.45"))
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(1, -1, 0x4000, 4, &[12])),
            Some(json!("-0.0012"))
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(2, 1, 0, 0, &[1, 23])),
            Some(json!("10023"))
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(0, 0, 0, 2, &[])),
            Some(json!("0.00"))
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(0, 0, 0xC000, 0, &[])),
            Some(json!("NaN"))
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(0, 0, 0xD000, 0, &[])),
            Some(json!("Infinity"))
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(0, 0, 0xF000, 0, &[])),
            Some(json!("-Infinity"))
        );

        assert_eq!(numeric_from_pg_binary(&[]), None);
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(-1, 0, 0, 0, &[])),
            None
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(1, 0, 0, -1, &[1])),
            None
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(2, 0, 0, 0, &[1])),
            None
        );
        assert_eq!(
            numeric_from_pg_binary(&pg_numeric_bytes(0, 0, 0x1234, 0, &[])),
            None
        );

        assert_eq!(numeric_value(b"42".to_vec()), Some(json!("42")));
        assert_eq!(
            numeric_value(pg_numeric_bytes(1, 0, 0, 0, &[7])),
            Some(json!("7"))
        );
        assert_eq!(numeric_value(vec![0, 0]), None);
        assert_eq!(numeric_value(vec![0xff; 8]), None);
    }

    #[test]
    fn mssql_values_decode_numeric_and_dates() {
        assert_eq!(
            mssql_numeric(tiberius::numeric::Numeric::new_with_scale(12345, 2)),
            "123.45"
        );
        assert_eq!(
            mssql_numeric(tiberius::numeric::Numeric::new_with_scale(-5, 0)),
            "-5"
        );
        assert_eq!(
            mssql_numeric(tiberius::numeric::Numeric::new_with_scale(5, 2)),
            "0.05"
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::Numeric(Some(
                tiberius::numeric::Numeric::new_with_scale(12345, 2)
            ))),
            json!("123.45")
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::DateTime(Some(
                tiberius::time::DateTime::new(0, 300)
            ))),
            json!("1900-01-01T00:00:01+00:00")
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::SmallDateTime(Some(
                tiberius::time::SmallDateTime::new(1, 0)
            ))),
            json!("1900-01-02T00:00:00+00:00")
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::Guid(Some(tiberius::Uuid::from_u128(
                0x1234
            )))),
            json!("00000000-0000-0000-0000-000000001234")
        );
    }

    #[test]
    fn urls_bracket_ipv6_and_sqlite_paths_are_recognized() {
        assert_eq!(host_for_url("::1"), "[::1]");
        assert_eq!(host_for_url("[::1]"), "[::1]");
        assert_eq!(host_for_url("db.local"), "db.local");
        assert!(looks_like_sqlite_path("/tmp/app.db"));
        assert!(looks_like_sqlite_path("./data.sqlite"));
        assert!(looks_like_sqlite_path("app.SQLITE3"));
        assert!(!looks_like_sqlite_path("db.local"));
        assert!(!looks_like_sqlite_path("  "));
        assert!(!sqlite_header("/definitely/missing/file.db"));
    }

    #[test]
    fn document_limit_rejects_oversized_payloads() {
        assert!(ensure_document_limit(MAX_TRANSFER_BYTES).is_ok());
        assert!(ensure_document_limit(MAX_TRANSFER_BYTES + 1).is_err());
    }

    #[tokio::test]
    async fn sqlite_queries_return_typed_rows() {
        let path = std::env::temp_dir().join(format!(
            "foundry-sqlite-{}-{}.db",
            std::process::id(),
            rand::random::<u32>()
        ));
        let path_text = path.to_string_lossy().to_string();
        let mut connection = SqliteConnectOptions::new()
            .filename(&path_text)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::query("CREATE TABLE items (id INTEGER, ratio REAL, name TEXT, note TEXT)")
            .execute(&mut connection)
            .await
            .unwrap();
        sqlx::query("INSERT INTO items VALUES (7, 1.5, 'hello', NULL)")
            .execute(&mut connection)
            .await
            .unwrap();
        drop(connection);

        let mut settings = config("sqlite");
        settings.path = path_text.clone();
        let value = execute(
            "ignored",
            &settings,
            "",
            "",
            "SELECT id, ratio, name, note FROM items",
        )
        .await
        .unwrap();
        assert_eq!(value["columns"], json!(["id", "ratio", "name", "note"]));
        assert_eq!(value["rows"], json!([[7, 1.5, "hello", null]]));
        assert_eq!(value["affected_rows"], json!(0));
        assert_eq!(value["truncated"], json!(false));

        let settings_database = ResourceConfig {
            dialect: "sqlite".into(),
            database: path_text.clone(),
            ..Default::default()
        };
        let value = execute(
            "",
            &settings_database,
            "",
            "",
            "SELECT COUNT(*) AS c FROM items",
        )
        .await
        .unwrap();
        assert_eq!(value["rows"], json!([[1]]));

        let value = execute(
            "ignored",
            &settings,
            "",
            "",
            "SELECT id, name FROM items WHERE 1 = 0",
        )
        .await
        .unwrap();
        assert_eq!(value["columns"], json!(["id", "name"]));
        assert_eq!(value["rows"], json!([]));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn sqlite_values_cover_typed_columns() {
        let path = std::env::temp_dir().join(format!(
            "foundry-sqlite-typed-{}-{}.db",
            std::process::id(),
            rand::random::<u32>()
        ));
        let path_text = path.to_string_lossy().to_string();
        let mut connection = SqliteConnectOptions::new()
            .filename(&path_text)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE typed (flag BOOLEAN, moment DATETIME, payload TEXT, label TEXT, ident BLOB, raw BLOB)",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO typed VALUES (1, '2026-01-02 03:04:05', '{\"a\":1}', 'plain', X'00112233445566778899aabbccddeeff', X'7879')",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        sqlx::query("INSERT INTO typed VALUES (NULL, NULL, NULL, NULL, NULL, NULL)")
            .execute(&mut connection)
            .await
            .unwrap();
        drop(connection);

        let settings = ResourceConfig {
            dialect: "sqlite".into(),
            path: path_text.clone(),
            ..Default::default()
        };
        let value = execute(
            "",
            &settings,
            "",
            "",
            "SELECT flag, moment, payload, label, ident, raw FROM typed",
        )
        .await
        .unwrap();
        assert_eq!(
            value["rows"][0],
            json!([
                1,
                "2026-01-02T03:04:05+00:00",
                {"a": 1},
                "plain",
                "00112233-4455-6677-8899-aabbccddeeff",
                "eHk="
            ])
        );
        assert_eq!(
            value["rows"][1],
            json!([null, null, null, null, null, null])
        );
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn sqlite_query_truncates_at_row_limit() {
        let path = std::env::temp_dir().join(format!(
            "foundry-sqlite-limit-{}-{}.db",
            std::process::id(),
            rand::random::<u32>()
        ));
        let path_text = path.to_string_lossy().to_string();
        let mut connection = SqliteConnectOptions::new()
            .filename(&path_text)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::query("CREATE TABLE items (n INTEGER)")
            .execute(&mut connection)
            .await
            .unwrap();
        for n in 0..(MAX_ROWS + 2) {
            sqlx::query("INSERT INTO items VALUES (?)")
                .bind(n as i64)
                .execute(&mut connection)
                .await
                .unwrap();
        }
        drop(connection);
        let settings = ResourceConfig {
            dialect: "sqlite".into(),
            path: path_text.clone(),
            ..Default::default()
        };
        let value = execute("", &settings, "", "", "SELECT n FROM items")
            .await
            .unwrap();
        assert_eq!(value["truncated"], json!(true));
        assert_eq!(value["rows"].as_array().unwrap().len(), MAX_ROWS);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn auto_detects_sqlite_from_path_or_file_header() {
        let path = std::env::temp_dir().join(format!(
            "foundry-sqlite-auto-{}-{}.db",
            std::process::id(),
            rand::random::<u32>()
        ));
        let path_text = path.to_string_lossy().to_string();
        let mut connection = SqliteConnectOptions::new()
            .filename(&path_text)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::query("CREATE TABLE t (n INTEGER)")
            .execute(&mut connection)
            .await
            .unwrap();
        drop(connection);

        let settings = ResourceConfig {
            dialect: "auto".into(),
            path: path_text.clone(),
            ..Default::default()
        };
        let value = execute("", &settings, "", "", "SELECT COUNT(*) AS c FROM t")
            .await
            .unwrap();
        assert_eq!(value["rows"], json!([[0]]));

        let settings = ResourceConfig {
            dialect: "".into(),
            ..Default::default()
        };
        let value = execute(&path_text, &settings, "", "", "SELECT COUNT(*) AS c FROM t")
            .await
            .unwrap();
        assert_eq!(value["rows"], json!([[0]]));

        let settings = ResourceConfig {
            dialect: "auto".into(),
            database: path_text.clone(),
            ..Default::default()
        };
        let value = execute("", &settings, "", "", "SELECT COUNT(*) AS c FROM t")
            .await
            .unwrap();
        assert_eq!(value["rows"], json!([[0]]));

        let settings = ResourceConfig {
            dialect: "auto".into(),
            ..Default::default()
        };
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("自动识别"));
        assert!(
            execute("/definitely/missing/auto.db", &settings, "", "", "SELECT 1")
                .await
                .unwrap_err()
                .contains("SQLite 连接失败")
        );
        let _ = std::fs::remove_file(path);
    }

    async fn tcp_probe_stub<F>(handler: F, accepts: usize) -> u16
    where
        F: Fn(TcpStream) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
            + Send
            + Sync
            + 'static,
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for _ in 0..accepts {
                let (socket, _) = listener.accept().await.unwrap();
                tokio::spawn(handler(socket));
            }
        });
        port
    }

    fn mysql_greeting(
        mut socket: TcpStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            let mut greeting = vec![0x4a, 0, 0, 0, 0x0a];
            greeting.extend_from_slice(b"8.0.0\0");
            let _ = socket.write_all(&greeting).await;
            let mut scratch = [0u8; 1];
            let _ = socket.read(&mut scratch).await;
        })
    }

    fn postgres_probe(
        mut socket: TcpStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            let mut request = [0u8; 8];
            if socket.read_exact(&mut request).await.is_ok()
                && request == [0u8, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f]
            {
                let _ = socket.write_all(b"N").await;
            }
        })
    }

    fn mssql_probe(
        mut socket: TcpStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            let mut header = [0u8; 8];
            if socket.read_exact(&mut header).await.is_ok() && header[0] == 0x12 {
                let reply = [0x04, 0x01, 0x00, 0x08, 0, 0, 1, 0];
                let _ = socket.write_all(&reply).await;
            }
        })
    }

    fn closing_probe(
        mut socket: TcpStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            let _ = socket.shutdown().await;
        })
    }

    fn short_probe(
        mut socket: TcpStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            let _ = socket.write_all(&[0, 0]).await;
            let _ = socket.shutdown().await;
        })
    }

    #[tokio::test]
    async fn auto_probes_network_dialects() {
        let mysql_port = tcp_probe_stub(mysql_greeting, 1).await;
        let settings = ResourceConfig {
            dialect: "auto".into(),
            port: Some(mysql_port),
            ..Default::default()
        };
        assert_eq!(
            detect_dialect("127.0.0.1", &settings).await.unwrap(),
            Dialect::MySql
        );

        let postgres_port = tcp_probe_stub(postgres_probe, 2).await;
        let settings = ResourceConfig {
            dialect: "auto".into(),
            port: Some(postgres_port),
            ..Default::default()
        };
        assert_eq!(
            detect_dialect("127.0.0.1", &settings).await.unwrap(),
            Dialect::Postgres
        );

        let mssql_port = tcp_probe_stub(mssql_probe, 3).await;
        let settings = ResourceConfig {
            dialect: "auto".into(),
            port: Some(mssql_port),
            ..Default::default()
        };
        assert_eq!(
            detect_dialect("127.0.0.1", &settings).await.unwrap(),
            Dialect::Mssql
        );

        let endpoint = http_stub(vec![
            crate::test_support::HttpReply::ok("Ok."),
            crate::test_support::HttpReply::ok("no"),
            crate::test_support::HttpReply::status(500, "no"),
        ])
        .await;
        let settings = ResourceConfig {
            dialect: "auto".into(),
            endpoint: endpoint.clone(),
            ..Default::default()
        };
        assert_eq!(
            detect_dialect("", &settings).await.unwrap(),
            Dialect::ClickHouse
        );
        assert!(detect_dialect("", &settings)
            .await
            .unwrap_err()
            .contains("无响应"));
        assert!(detect_dialect("", &settings)
            .await
            .unwrap_err()
            .contains("无响应"));

        let closing_port = tcp_probe_stub(closing_probe, 4).await;
        let settings = ResourceConfig {
            dialect: "auto".into(),
            port: Some(closing_port),
            ..Default::default()
        };
        assert!(detect_dialect("127.0.0.1", &settings)
            .await
            .unwrap_err()
            .contains("无法自动识别"));

        assert!(!probe_dialect("127.0.0.1", closing_port, Dialect::Sqlite).await);

        let short_port = tcp_probe_stub(short_probe, 1).await;
        assert!(!probe_mysql("127.0.0.1", short_port).await);
    }

    #[tokio::test]
    async fn query_readonly_covers_begin_rollback_and_error_paths() {
        let connection = SqliteConnectOptions::new()
            .filename(":memory:")
            .connect()
            .await
            .unwrap();
        let value = query_readonly::<sqlx::Sqlite>(
            Ok(connection),
            "SQLite",
            Some("SELECT 1"),
            Some("SELECT 1"),
            "SELECT 1 AS n",
        )
        .await
        .unwrap();
        assert_eq!(value["rows"], json!([[1]]));

        let connection = SqliteConnectOptions::new()
            .filename(":memory:")
            .connect()
            .await
            .unwrap();
        let error = query_readonly::<sqlx::Sqlite>(
            Ok(connection),
            "SQLite",
            Some("NOT VALID"),
            None,
            "SELECT 1",
        )
        .await
        .unwrap_err();
        assert!(error.contains("开启只读模式失败"), "{error}");

        let connection = SqliteConnectOptions::new()
            .filename(":memory:")
            .connect()
            .await
            .unwrap();
        let error = query_readonly::<sqlx::Sqlite>(
            Ok(connection),
            "SQLite",
            None,
            Some("NOT VALID"),
            "SELECT 1",
        )
        .await
        .unwrap_err();
        assert!(error.contains("结束只读事务失败"), "{error}");

        let connection = SqliteConnectOptions::new()
            .filename(":memory:")
            .connect()
            .await
            .unwrap();
        let error = query_readonly::<sqlx::Sqlite>(
            Ok(connection),
            "SQLite",
            None,
            None,
            "SELECT * FROM missing_table",
        )
        .await
        .unwrap_err();
        assert!(error.contains("查询失败"), "{error}");

        let error = query_readonly::<sqlx::Sqlite>(
            Err(sqlx::Error::Configuration("boom".into())),
            "SQLite",
            None,
            None,
            "SELECT 1",
        )
        .await
        .unwrap_err();
        assert!(error.contains("连接失败"), "{error}");
    }

    #[tokio::test]
    async fn auto_detection_reports_no_match_without_port() {
        let settings = ResourceConfig {
            dialect: "auto".into(),
            ..Default::default()
        };
        let error = detect_dialect("127.0.0.1", &settings).await.unwrap_err();
        assert!(error.contains("无法自动识别"), "{error}");
    }

    #[tokio::test]
    async fn sqlite_rejects_missing_and_unwritable_paths() {
        let settings = config("sqlite");
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("配置文件路径"));
        let settings = ResourceConfig {
            dialect: "sqlite".into(),
            path: "/definitely/missing/dir/db.sqlite".into(),
            ..Default::default()
        };
        let error = execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err();
        assert!(error.contains("SQLite 连接失败"), "{error}");
    }

    #[tokio::test]
    async fn execute_rejects_writes_and_unknown_dialects() {
        let settings = config("sqlite");
        assert!(execute("", &settings, "", "", "DELETE FROM items")
            .await
            .unwrap_err()
            .contains("只读模式拒绝"));
        let settings = config("oracle");
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("不支持的 SQL 方言"));
    }

    #[tokio::test]
    async fn mysql_and_postgres_report_connection_failures() {
        let address = closed_address().await;
        let (host, port) = split_host_port(&address);
        let mut settings = config("mysql");
        settings.port = Some(port);
        settings.database = "app".into();
        assert!(execute(&host, &settings, "u", "p", "SELECT 1")
            .await
            .unwrap_err()
            .contains("连接失败"));

        let mut settings = config("mariadb");
        settings.port = Some(port);
        assert!(execute(&host, &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("连接失败"));

        let mut settings = config("postgres");
        settings.port = Some(port);
        settings.database = "app".into();
        assert!(execute(&host, &settings, "u", "p", "SELECT 1")
            .await
            .unwrap_err()
            .contains("连接失败"));

        let mut settings = config("postgresql");
        settings.port = Some(port);
        assert!(execute(&host, &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("连接失败"));
    }

    #[tokio::test]
    async fn clickhouse_reads_json_results() {
        let body = json!({
            "meta": [{"name": "a"}, {"name": "b"}],
            "data": [{"a": 1, "b": "x"}]
        })
        .to_string();
        let endpoint = http_stub(vec![HttpReply::ok(body)]).await;
        let mut settings = config("clickhouse");
        settings.endpoint = endpoint;
        settings.database = "analytics".into();
        let value = execute("ignored", &settings, "user", "pass", "SELECT 1")
            .await
            .unwrap();
        assert_eq!(value["columns"], json!(["a", "b"]));
        assert_eq!(value["rows"], json!([[1, "x"]]));
        assert_eq!(value["truncated"], json!(false));

        let mut settings = config("clickhouse");
        settings.port = Some(1);
        let error = execute("127.0.0.1", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err();
        assert!(error.contains("ClickHouse 请求失败"), "{error}");
    }

    #[tokio::test]
    async fn clickhouse_surfaces_query_errors_and_limits() {
        let endpoint = http_stub(vec![HttpReply::status(500, "boom")]).await;
        let mut settings = config("clickhouse");
        settings.endpoint = endpoint;
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("ClickHouse 查询失败"));

        let endpoint =
            http_stub(vec![HttpReply::ok(json!({"exception": "bad"}).to_string())]).await;
        settings.endpoint = endpoint;
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("bad"));

        let endpoint = http_stub(vec![HttpReply::ok("not json")]).await;
        settings.endpoint = endpoint;
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("解析失败"));

        let endpoint = http_stub(vec![HttpReply::ok("x".repeat(MAX_TRANSFER_BYTES + 1))]).await;
        settings.endpoint = endpoint;
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("上限"));

        let endpoint = http_stub(vec![HttpReply::declared_length(b"x".to_vec(), 10)]).await;
        settings.endpoint = endpoint;
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("响应读取失败"));
    }

    #[tokio::test]
    async fn clickhouse_truncates_at_the_row_limit() {
        let rows: Vec<Value> = (0..MAX_ROWS).map(|index| json!({"a": index})).collect();
        let body = json!({"meta": [{"name": "a"}], "data": rows}).to_string();
        let endpoint = http_stub(vec![HttpReply::ok(body)]).await;
        let mut settings = config("clickhouse");
        settings.endpoint = endpoint;
        let value = execute("", &settings, "", "", "SELECT 1").await.unwrap();
        assert_eq!(value["truncated"], json!(true));
    }

    #[tokio::test]
    async fn clickhouse_rejects_streamed_oversized_responses() {
        let endpoint = http_stub(vec![HttpReply {
            status: 200,
            body: vec![b'x'; MAX_TRANSFER_BYTES + 1],
            content_length: None,
            omit_content_length: true,
            delay: std::time::Duration::ZERO,
        }])
        .await;
        let mut settings = config("clickhouse");
        settings.endpoint = endpoint;
        assert!(execute("", &settings, "", "", "SELECT 1")
            .await
            .unwrap_err()
            .contains("大小上限"));
    }

    #[tokio::test]
    async fn mssql_reports_connect_failures() {
        let address = closed_address().await;
        let (host, port) = split_host_port(&address);
        let mut settings = config("mssql");
        settings.port = Some(port);
        let error = execute(&host, &settings, "u", "p", "SELECT 1")
            .await
            .unwrap_err();
        assert!(error.contains("MSSQL 连接失败"), "{error}");
    }

    fn pg_message(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&((payload.len() + 4) as i32).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn pg_row_description_typed(name: &str, oid: i32, size: i16) -> Vec<u8> {
        let mut payload = 1i16.to_be_bytes().to_vec();
        payload.extend_from_slice(name.as_bytes());
        payload.push(0);
        payload.extend_from_slice(&0i32.to_be_bytes());
        payload.extend_from_slice(&0i16.to_be_bytes());
        payload.extend_from_slice(&oid.to_be_bytes());
        payload.extend_from_slice(&size.to_be_bytes());
        payload.extend_from_slice(&(-1i32).to_be_bytes());
        payload.extend_from_slice(&0i16.to_be_bytes());
        pg_message(b'T', &payload)
    }

    fn pg_row_description(name: &str) -> Vec<u8> {
        pg_row_description_typed(name, 16, 1)
    }

    fn pg_data_row(value: &[u8]) -> Vec<u8> {
        let mut row = 1i16.to_be_bytes().to_vec();
        row.extend_from_slice(&(value.len() as i32).to_be_bytes());
        row.extend_from_slice(value);
        pg_message(b'D', &row)
    }

    async fn read_pg_message(socket: &mut TcpStream) -> std::io::Result<Option<(u8, Vec<u8>)>> {
        let mut kind = [0u8; 1];
        match socket.read(&mut kind).await {
            Ok(0) | Err(_) => return Ok(None),
            Ok(_) => {}
        }
        let mut header = [0u8; 4];
        socket.read_exact(&mut header).await?;
        let length = i32::from_be_bytes(header);
        let mut payload = vec![0u8; usize::try_from(length - 4).unwrap_or(0)];
        socket.read_exact(&mut payload).await?;
        Ok(Some((kind[0], payload)))
    }

    async fn read_pg_startup(socket: &mut TcpStream) -> std::io::Result<Vec<u8>> {
        let mut header = [0u8; 4];
        socket.read_exact(&mut header).await?;
        let length = i32::from_be_bytes(header);
        let mut payload = vec![0u8; usize::try_from(length - 4).unwrap_or(0)];
        socket.read_exact(&mut payload).await?;
        Ok(payload)
    }

    async fn pg_stub(mut socket: TcpStream) -> std::io::Result<()> {
        let startup = read_pg_startup(&mut socket).await?;
        if startup == 80_877_103i32.to_be_bytes() {
            socket.write_all(b"N").await?;
            read_pg_startup(&mut socket).await?;
        }
        let mut hello = pg_message(b'R', &0i32.to_be_bytes());
        hello.extend_from_slice(&pg_message(b'S', b"server_version\x0016.0\0"));
        hello.extend_from_slice(&pg_message(b'K', &[0u8; 8]));
        hello.extend_from_slice(&pg_message(b'Z', b"I"));
        socket.write_all(&hello).await?;
        let mut mode = 0u8;
        while let Some((kind, payload)) = read_pg_message(&mut socket).await? {
            let mut reply = Vec::new();
            if kind == b'P' {
                let query = payload.split(|byte| *byte == 0).nth(1).unwrap_or(&[]);
                mode = if query.starts_with(b"SELECT amount FROM prices") {
                    2
                } else if query.starts_with(b"SELECT badamount FROM prices") {
                    3
                } else if query.starts_with(b"SELECT nullamount FROM prices") {
                    4
                } else if query.starts_with(b"SELECT") {
                    1
                } else {
                    0
                };
                reply.extend_from_slice(&pg_message(b'1', &[]));
            } else if kind == b'D' {
                reply.extend_from_slice(&pg_message(b't', &0i16.to_be_bytes()));
                if mode == 2 {
                    reply.extend_from_slice(&pg_row_description_typed("amount", 1700, -1));
                } else if mode == 3 {
                    reply.extend_from_slice(&pg_row_description_typed("badamount", 1700, -1));
                } else if mode == 4 {
                    reply.extend_from_slice(&pg_row_description_typed("nullamount", 1700, -1));
                } else if mode == 1 {
                    reply.extend_from_slice(&pg_row_description("flag"));
                } else {
                    reply.extend_from_slice(&pg_message(b'n', &[]));
                }
            } else if kind == b'B' {
                reply.extend_from_slice(&pg_message(b'2', &[]));
            } else if kind == b'E' {
                if mode == 2 {
                    reply.extend_from_slice(&pg_data_row(&pg_numeric_bytes(
                        2,
                        0,
                        0,
                        2,
                        &[123, 4500],
                    )));
                    reply.extend_from_slice(&pg_message(b'C', b"SELECT 1\0"));
                } else if mode == 3 {
                    reply.extend_from_slice(&pg_data_row(&[0, 0]));
                    reply.extend_from_slice(&pg_message(b'C', b"SELECT 1\0"));
                } else if mode == 4 {
                    let mut row = 1i16.to_be_bytes().to_vec();
                    row.extend_from_slice(&(-1i32).to_be_bytes());
                    reply.extend_from_slice(&pg_message(b'D', &row));
                    reply.extend_from_slice(&pg_message(b'C', b"SELECT 1\0"));
                } else if mode == 1 {
                    reply.extend_from_slice(&pg_data_row(&[1]));
                    reply.extend_from_slice(&pg_data_row(&[0]));
                    reply.extend_from_slice(&pg_message(b'C', b"SELECT 1\0"));
                } else {
                    reply.extend_from_slice(&pg_message(b'C', b"ROLLBACK\0"));
                }
            } else if kind == b'C' {
                reply.extend_from_slice(&pg_message(b'3', &[]));
            } else {
                reply.extend_from_slice(&pg_message(b'Z', b"I"));
            }
            socket.write_all(&reply).await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn postgres_decodes_boolean_columns() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (socket, _) = listener.accept().await.unwrap();
                pg_stub(socket).await?;
            }
            Ok::<(), std::io::Error>(())
        });
        let mut settings = config("postgres");
        settings.port = Some(port);
        let value = execute("127.0.0.1", &settings, "", "", "SELECT flag FROM flags")
            .await
            .unwrap();
        assert_eq!(value["columns"], json!(["flag"]));
        assert_eq!(value["rows"], json!([[true], [false]]));

        let mut plain = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        plain.write_all(&[0, 0, 0, 9, 0, 3, 0, 0, 0]).await.unwrap();
        let mut greeting = [0u8; 1];
        plain.read_exact(&mut greeting).await.unwrap();
        drop(plain);
        server.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn postgres_decodes_numeric_columns_and_falls_back_to_base64() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (socket, _) = listener.accept().await.unwrap();
                pg_stub(socket).await?;
            }
            Ok::<(), std::io::Error>(())
        });
        let mut settings = config("postgres");
        settings.port = Some(port);
        let value = execute("127.0.0.1", &settings, "", "", "SELECT amount FROM prices")
            .await
            .unwrap();
        assert_eq!(value["columns"], json!(["amount"]));
        assert_eq!(value["rows"], json!([["123.45"]]));

        let bad = execute(
            "127.0.0.1",
            &settings,
            "",
            "",
            "SELECT badamount FROM prices",
        )
        .await
        .unwrap();
        assert_eq!(bad["columns"], json!(["badamount"]));
        assert_eq!(bad["rows"], json!([["AAA="]]));

        let null = execute(
            "127.0.0.1",
            &settings,
            "",
            "",
            "SELECT nullamount FROM prices",
        )
        .await
        .unwrap();
        assert_eq!(null["columns"], json!(["nullamount"]));
        assert_eq!(null["rows"], json!([[null]]));
        server.await.unwrap().unwrap();
    }

    fn push_packet(packets: &mut Vec<u8>, kind: u8, status: u8, payload: &[u8]) {
        let length = (payload.len() + 8) as u16;
        packets.push(kind);
        packets.push(status);
        packets.extend_from_slice(&length.to_be_bytes());
        packets.extend_from_slice(&[0, 0, 0, 0]);
        packets.extend_from_slice(payload);
    }

    fn prelogin_response() -> Vec<u8> {
        // Version (6 bytes), encryption = NotSupported (2), thread id (4), MARS (1).
        let fields: &[(u8, u16, &[u8])] = &[
            (0x00, 6, &[0x0f, 0x00, 0x07, 0xd0, 0x00, 0x00]),
            (0x01, 1, &[0x02]),
            (0x03, 4, &[0, 0, 0, 0]),
            (0x04, 1, &[0]),
        ];
        let mut payload = Vec::new();
        let mut offset = (fields.len() * 5 + 1) as u16;
        for (token, len, _) in fields {
            payload.push(*token);
            payload.extend_from_slice(&offset.to_be_bytes());
            payload.extend_from_slice(&len.to_be_bytes());
            offset += *len;
        }
        payload.push(0xff);
        for (_, _, data) in fields {
            payload.extend_from_slice(data);
        }
        payload
    }

    fn b_varchar(text: &str) -> Vec<u8> {
        let mut out = vec![text.len() as u8];
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    fn login_ack_payload() -> Vec<u8> {
        let mut out = vec![0xad];
        out.extend_from_slice(&[0x00, 0x00]); // length
        out.push(0x01); // SQL_TSQL
        out.extend_from_slice(&0x7400_0004u32.to_be_bytes());
        out.extend_from_slice(&b_varchar("Microsoft SQL Server"));
        out.extend_from_slice(&[0x0f, 0x00, 0x07, 0xd0]);
        out
    }

    fn done_payload() -> Vec<u8> {
        let mut out = vec![0xfd];
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        out
    }

    fn col_metadata_payload() -> Vec<u8> {
        // Three columns: INT4, BIGINT, NVARCHAR(20).
        let mut out = vec![0x81];
        out.extend_from_slice(&3u16.to_le_bytes());
        // INT4 column "id"
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.push(0x38);
        out.extend_from_slice(&b_varchar("id"));
        // INT8 column "big"
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.push(0x7f);
        out.extend_from_slice(&b_varchar("big"));
        // NVARCHAR column "name": type 0xe7, max length 40, collation 5 bytes
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.push(0xe7);
        out.extend_from_slice(&40u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.push(0u8);
        out.extend_from_slice(&b_varchar("name"));
        out
    }

    fn row_payload() -> Vec<u8> {
        // 4-byte INT4, 8-byte INT8, then a 16-byte NVARCHAR (length-prefixed u16).
        let mut out = vec![0xd1];
        out.extend_from_slice(&7i32.to_le_bytes());
        out.extend_from_slice(&123456789i64.to_le_bytes());
        let text: Vec<u16> = "hello".encode_utf16().collect();
        out.extend_from_slice(&((text.len() * 2) as u16).to_le_bytes());
        for unit in text {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    /// Minimal TDS server: Prelogin -> LoginAck/Done -> query ColMetaData/Row/Done.
    async fn tds_stub() -> (String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            // Prelogin request
            let mut header = [0u8; 8];
            socket.read_exact(&mut header).await.unwrap();
            let length = u16::from_be_bytes([header[2], header[3]]) as usize;
            let mut body = vec![0u8; length.saturating_sub(8)];
            socket.read_exact(&mut body).await.unwrap();
            let mut reply = Vec::new();
            push_packet(&mut reply, 0x04, 0x01, &prelogin_response());
            socket.write_all(&reply).await.unwrap();
            // Login request (header + payload)
            socket.read_exact(&mut header).await.unwrap();
            let length = u16::from_be_bytes([header[2], header[3]]) as usize;
            let mut login = vec![0u8; length.saturating_sub(8)];
            socket.read_exact(&mut login).await.unwrap();
            let mut reply = Vec::new();
            let mut login_payload = login_ack_payload();
            login_payload.extend_from_slice(&done_payload());
            push_packet(&mut reply, 0x04, 0x01, &login_payload);
            socket.write_all(&reply).await.unwrap();
            // Query batch request
            socket.read_exact(&mut header).await.unwrap();
            let length = u16::from_be_bytes([header[2], header[3]]) as usize;
            let mut batch = vec![0u8; length.saturating_sub(8)];
            socket.read_exact(&mut batch).await.unwrap();
            let mut reply = Vec::new();
            let mut result = col_metadata_payload();
            result.extend_from_slice(&row_payload());
            result.extend_from_slice(&done_payload());
            push_packet(&mut reply, 0x04, 0x01, &result);
            socket.write_all(&reply).await.unwrap();
        });
        (address.to_string(), task)
    }

    #[tokio::test]
    async fn mssql_executes_queries_and_surfaces_login_query_and_result_errors() {
        let (address, server) = tds_stub().await;
        let (host, port) = split_host_port(&address);
        let settings = ResourceConfig {
            dialect: "mssql".into(),
            port: Some(port),
            database: "app".into(),
            ..Default::default()
        };
        let value = execute_mssql_with_encryption(
            &host,
            &settings,
            "sa",
            "pw",
            "SELECT id, big, name FROM items",
            tiberius::EncryptionLevel::NotSupported,
        )
        .await
        .unwrap();
        assert_eq!(value["columns"], json!(["id", "big", "name"]));
        assert_eq!(value["rows"], json!([[7, 123456789, "hello"]]));
        assert_eq!(value["truncated"], json!(false));
        server.await.unwrap();

        // Login failure: the server hangs up right after the prelogin reply.
        let login_address = closing_tds_stub().await;
        let (login_host, login_port) = split_host_port(&login_address);
        let login_settings = ResourceConfig {
            dialect: "mssql".into(),
            port: Some(login_port),
            ..Default::default()
        };
        let error = execute_mssql_with_encryption(
            &login_host,
            &login_settings,
            "sa",
            "pw",
            "SELECT 1",
            tiberius::EncryptionLevel::NotSupported,
        )
        .await
        .unwrap_err();
        assert!(error.contains("MSSQL 登录失败"), "{error}");

        // Query failure: an invalid token type on the batch reply.
        let query_address = invalid_token_tds_stub(false).await;
        let (query_host, query_port) = split_host_port(&query_address);
        let query_settings = ResourceConfig {
            dialect: "mssql".into(),
            port: Some(query_port),
            ..Default::default()
        };
        let error = execute_mssql_with_encryption(
            &query_host,
            &query_settings,
            "sa",
            "pw",
            "SELECT 1",
            tiberius::EncryptionLevel::NotSupported,
        )
        .await
        .unwrap_err();
        assert!(error.contains("MSSQL 查询失败"), "{error}");

        // Result read failure: valid column metadata followed by an invalid token.
        let result_address = invalid_token_tds_stub(true).await;
        let (result_host, result_port) = split_host_port(&result_address);
        let result_settings = ResourceConfig {
            dialect: "mssql".into(),
            port: Some(result_port),
            ..Default::default()
        };
        let error = execute_mssql_with_encryption(
            &result_host,
            &result_settings,
            "sa",
            "pw",
            "SELECT 1",
            tiberius::EncryptionLevel::NotSupported,
        )
        .await
        .unwrap_err();
        assert!(error.contains("MSSQL 结果读取失败"), "{error}");
    }

    /// TDS server that answers prelogin, then closes before the login reply.
    async fn closing_tds_stub() -> String {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_tds_message(&mut socket).await.unwrap();
            let mut reply = Vec::new();
            push_packet(&mut reply, 0x04, 0x01, &prelogin_response());
            socket.write_all(&reply).await.unwrap();
            drop(socket);
        });
        address.to_string()
    }

    /// TDS server that completes prelogin and login, then returns an invalid
    /// token either directly (query failure) or after valid column metadata
    /// (result read failure).
    async fn invalid_token_tds_stub(with_metadata: bool) -> String {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_tds_message(&mut socket).await.unwrap();
            let mut reply = Vec::new();
            push_packet(&mut reply, 0x04, 0x01, &prelogin_response());
            socket.write_all(&reply).await.unwrap();
            read_tds_message(&mut socket).await.unwrap();
            let mut reply = Vec::new();
            let mut login_payload = login_ack_payload();
            login_payload.extend_from_slice(&done_payload());
            push_packet(&mut reply, 0x04, 0x01, &login_payload);
            socket.write_all(&reply).await.unwrap();
            read_tds_message(&mut socket).await.unwrap();
            let mut payload = Vec::new();
            if with_metadata {
                payload.extend_from_slice(&col_metadata_payload());
            }
            payload.push(0x00);
            let mut reply = Vec::new();
            push_packet(&mut reply, 0x04, 0x01, &payload);
            socket.write_all(&reply).await.unwrap();
        });
        address.to_string()
    }

    async fn read_tds_message(socket: &mut tokio::net::TcpStream) -> Option<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        let mut header = [0u8; 8];
        socket.read_exact(&mut header).await.ok()?;
        let length = u16::from_be_bytes([header[2], header[3]]) as usize;
        let mut body = vec![0u8; length.saturating_sub(8)];
        socket.read_exact(&mut body).await.ok()?;
        Some(body)
    }

    #[test]
    fn mssql_config_and_values_cover_supported_column_types() {
        let settings = ResourceConfig {
            dialect: "mssql".into(),
            port: Some(1433),
            database: "app".into(),
            ..Default::default()
        };
        let configured = mssql_config(
            "db.local",
            &settings,
            "sa",
            "pw",
            tiberius::EncryptionLevel::Required,
        );
        assert_eq!(configured.get_addr(), "db.local:1433");
        assert!(matches!(
            mssql_value(tiberius::ColumnData::I32(Some(7))),
            Value::Number(_)
        ));
        assert_eq!(mssql_value(tiberius::ColumnData::I16(Some(-7))), json!(-7));
        assert_eq!(mssql_value(tiberius::ColumnData::I32(Some(7))), json!(7));
        assert_eq!(mssql_value(tiberius::ColumnData::I64(Some(9))), json!(9));
        assert_eq!(mssql_value(tiberius::ColumnData::U8(Some(3))), json!(3));
        assert_eq!(
            mssql_value(tiberius::ColumnData::F32(Some(1.5))),
            json!(1.5)
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::F64(Some(1.5))),
            json!(1.5)
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::Bit(Some(true))),
            json!(true)
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::String(Some(
                std::borrow::Cow::Borrowed("hi")
            ))),
            json!("hi")
        );
        assert_eq!(mssql_value(tiberius::ColumnData::I32(None)), Value::Null);
        assert_eq!(
            mssql_value(tiberius::ColumnData::Binary(Some(
                std::borrow::Cow::Borrowed(b"x")
            ))),
            json!("eA==")
        );
        assert_eq!(
            mssql_value(tiberius::ColumnData::Xml(Some(std::borrow::Cow::Owned(
                tiberius::xml::XmlData::new("<a/>")
            )))),
            json!("<a/>")
        );
    }

    #[tokio::test]
    async fn mssql_reads_rows_through_the_wire_protocol() {
        use tokio::net::TcpStream;
        use tokio_util::compat::TokioAsyncWriteCompatExt;

        let (address, server) = tds_stub().await;
        let (host, port) = split_host_port(&address);
        let settings = ResourceConfig {
            dialect: "mssql".into(),
            port: Some(port),
            database: "app".into(),
            ..Default::default()
        };
        let mssql = mssql_config(
            &host,
            &settings,
            "sa",
            "pw",
            tiberius::EncryptionLevel::NotSupported,
        );
        let tcp = TcpStream::connect(mssql.get_addr()).await.unwrap();
        tcp.set_nodelay(true).unwrap();
        let mut client = tiberius::Client::connect(mssql, tcp.compat_write())
            .await
            .unwrap();
        let stream = client
            .simple_query("SELECT id, big, name FROM items")
            .await
            .unwrap();
        let rows = stream.into_first_result().await.unwrap();
        let columns: Vec<String> = rows[0]
            .columns()
            .iter()
            .map(|c| c.name().to_string())
            .collect();
        assert_eq!(columns, vec!["id", "big", "name"]);
        let values: Vec<Value> = rows
            .into_iter()
            .next()
            .unwrap()
            .into_iter()
            .map(mssql_value)
            .collect();
        assert_eq!(values, vec![json!(7), json!(123456789), json!("hello")]);
        server.await.unwrap();
    }
}
