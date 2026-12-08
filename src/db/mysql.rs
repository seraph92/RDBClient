// MySQL 및 MariaDB 접속, 메타데이터 조회, 쿼리 실행을 담당하는 드라이버

use crate::config::ConnectionProfile;
use crate::db::{
    is_select_like_query, ColumnInfo, DbDriver, IndexInfo, QueryResult, TableDetail, TableSummary,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use rust_decimal::Decimal;
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlRow};
use sqlx::pool::PoolConnection;
use sqlx::{Column, MySql, MySqlPool, Row, TypeInfo, ValueRef};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub struct MysqlDriver {
    pool: MySqlPool,
    auto_commit: AtomicBool,
    tx_conn: Mutex<Option<PoolConnection<MySql>>>,
}

impl MysqlDriver {
    pub async fn connect(profile: &ConnectionProfile) -> Result<Self> {
        let port = if profile.port == 0 { 3306 } else { profile.port };
        let mut opts = MySqlConnectOptions::new()
            .host(&profile.host)
            .port(port)
            .username(&profile.username)
            .password(&profile.password);

        if !profile.database.trim().is_empty() {
            opts = opts.database(&profile.database);
        }

        let pool = MySqlPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(opts)
            .await
            .with_context(|| {
                format!(
                    "MySQL/MariaDB 접속 실패 ({}:{} / DB: {})",
                    profile.host, port, profile.database
                )
            })?;

        Ok(Self {
            pool,
            auto_commit: AtomicBool::new(true),
            tx_conn: Mutex::new(None),
        })
    }
}

#[async_trait]
impl DbDriver for MysqlDriver {
    async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .context("MySQL/MariaDB 연결 확인 실패")?;
        Ok(())
    }

    async fn list_schemas(&self) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA \
             WHERE SCHEMA_NAME NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
             ORDER BY SCHEMA_NAME",
        )
        .fetch_all(&self.pool)
        .await
        .context("MySQL 스키마 목록 조회 실패")?;

        let mut schemas = Vec::with_capacity(rows.len());
        for r in rows {
            schemas.push(r.try_get("SCHEMA_NAME")?);
        }
        Ok(schemas)
    }

    async fn list_tables(&self, schema: &str) -> Result<Vec<TableSummary>> {
        let rows = sqlx::query(
            "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = ? \
             ORDER BY TABLE_TYPE, TABLE_NAME",
        )
        .bind(schema)
        .fetch_all(&self.pool)
        .await
        .context("MySQL 테이블 목록 조회 실패")?;

        let mut tables = Vec::with_capacity(rows.len());
        for r in rows {
            let name: String = r.try_get("TABLE_NAME")?;
            let raw_type: String = r.try_get("TABLE_TYPE")?;
            let table_type = if raw_type.contains("VIEW") {
                "VIEW".to_string()
            } else {
                "TABLE".to_string()
            };
            tables.push(TableSummary {
                schema: schema.to_string(),
                name,
                table_type,
            });
        }
        Ok(tables)
    }

    async fn describe_table(&self, schema: &str, table: &str) -> Result<TableDetail> {
        let col_rows = sqlx::query(
            "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT \
             FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
             ORDER BY ORDINAL_POSITION",
        )
        .bind(schema)
        .bind(table)
        .fetch_all(&self.pool)
        .await
        .with_context(|| format!("MySQL 테이블 구조 조회 실패: {}.{}", schema, table))?;

        let mut columns = Vec::with_capacity(col_rows.len());
        for r in col_rows {
            let name: String = r.try_get("COLUMN_NAME")?;
            let data_type: String = r.try_get("COLUMN_TYPE")?;
            let is_nullable: String = r.try_get("IS_NULLABLE")?;
            let column_key: String = r.try_get("COLUMN_KEY").unwrap_or_default();
            let default_value: Option<String> = r.try_get("COLUMN_DEFAULT").ok().flatten();
            columns.push(ColumnInfo {
                name,
                data_type,
                nullable: is_nullable == "YES",
                is_pk: column_key == "PRI",
                default_value,
            });
        }

        let idx_rows = sqlx::query(
            "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME \
             FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
             ORDER BY INDEX_NAME, SEQ_IN_INDEX",
        )
        .bind(schema)
        .bind(table)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let mut grouped: BTreeMap<String, (bool, Vec<String>)> = BTreeMap::new();
        for r in idx_rows {
            let idx_name: String = r.try_get("INDEX_NAME")?;
            let non_unique: i64 = r.try_get("NON_UNIQUE").unwrap_or(1);
            let col_name: String = r.try_get("COLUMN_NAME").unwrap_or_default();
            let entry = grouped
                .entry(idx_name)
                .or_insert_with(|| (non_unique == 0, Vec::new()));
            entry.1.push(col_name);
        }

        let indexes = grouped
            .into_iter()
            .map(|(name, (is_unique, columns))| IndexInfo {
                is_primary: name == "PRIMARY",
                name,
                columns,
                is_unique,
            })
            .collect();

        Ok(TableDetail {
            schema: schema.to_string(),
            table: table.to_string(),
            columns,
            indexes,
        })
    }

    async fn get_table_ddl(&self, schema: &str, table: &str) -> Result<String> {
        let sql = format!(
            "SHOW CREATE TABLE {}.{}",
            quote_ident(schema),
            quote_ident(table)
        );
        if let Ok(row) = sqlx::query(&sql).fetch_one(&self.pool).await {
            if let Ok(ddl) = row.try_get::<String, _>(1) {
                return Ok(format!("{};\n", ddl.trim_end_matches(';')));
            }
        }
        let detail = self.describe_table(schema, table).await?;
        Ok(crate::db::synthesize_ddl(&detail))
    }

    async fn execute_query(&self, sql: &str) -> Result<QueryResult> {
        let start = Instant::now();
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            if is_select_like_query(sql) {
                let rows = sqlx::query(sql)
                    .fetch_all(&mut **conn)
                    .await
                    .context("MySQL 쿼리 실행 실패")?;
                let elapsed_ms = start.elapsed().as_millis();
                Ok(rows_to_result(&rows, elapsed_ms))
            } else {
                let res = sqlx::query(sql)
                    .execute(&mut **conn)
                    .await
                    .context("MySQL 명령 실행 실패")?;
                let elapsed_ms = start.elapsed().as_millis();
                Ok(QueryResult::empty_dml(res.rows_affected(), elapsed_ms))
            }
        } else if is_select_like_query(sql) {
            let rows = sqlx::query(sql)
                .fetch_all(&self.pool)
                .await
                .context("MySQL 쿼리 실행 실패")?;
            let elapsed_ms = start.elapsed().as_millis();
            Ok(rows_to_result(&rows, elapsed_ms))
        } else {
            let res = sqlx::query(sql)
                .execute(&self.pool)
                .await
                .context("MySQL 명령 실행 실패")?;
            let elapsed_ms = start.elapsed().as_millis();
            Ok(QueryResult::empty_dml(res.rows_affected(), elapsed_ms))
        }
    }

    async fn set_auto_commit(&self, enabled: bool) -> Result<()> {
        let prev = self.auto_commit.swap(enabled, Ordering::Relaxed);
        let mut guard = self.tx_conn.lock().await;
        if prev && !enabled {
            let mut conn = self.pool.acquire().await.context("MySQL 트랜잭션 연결 획득 실패")?;
            sqlx::query("START TRANSACTION").execute(&mut *conn).await.context("MySQL START TRANSACTION 실패")?;
            *guard = Some(conn);
        } else if !prev && enabled {
            if let Some(mut conn) = guard.take() {
                sqlx::query("COMMIT").execute(&mut *conn).await.context("MySQL COMMIT 실패")?;
            }
        }
        Ok(())
    }

    async fn commit(&self) -> Result<()> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            sqlx::query("COMMIT").execute(&mut **conn).await.context("MySQL COMMIT 실패")?;
            if !self.auto_commit.load(Ordering::Relaxed) {
                sqlx::query("START TRANSACTION").execute(&mut **conn).await.context("MySQL START TRANSACTION 실패")?;
            }
        }
        Ok(())
    }

    async fn rollback(&self) -> Result<()> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            sqlx::query("ROLLBACK").execute(&mut **conn).await.context("MySQL ROLLBACK 실패")?;
            if !self.auto_commit.load(Ordering::Relaxed) {
                sqlx::query("START TRANSACTION").execute(&mut **conn).await.context("MySQL START TRANSACTION 실패")?;
            }
        }
        Ok(())
    }

    async fn preview_table(&self, schema: &str, table: &str, limit: usize) -> Result<QueryResult> {
        let sql = format!(
            "SELECT * FROM {}.{} LIMIT {}",
            quote_ident(schema),
            quote_ident(table),
            limit
        );
        self.execute_query(&sql).await
    }

    async fn explain_query(&self, sql: &str) -> Result<QueryResult> {
        let cleaned = sql.trim().trim_end_matches(';').trim();
        let explain_sql = format!("EXPLAIN {}", cleaned);
        self.execute_query(&explain_sql).await
    }
}

fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

fn rows_to_result(rows: &[MySqlRow], elapsed_ms: u128) -> QueryResult {
    if rows.is_empty() {
        return QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: 0,
            elapsed_ms,
            is_select: true,
            has_more: false,
        };
    }

    let columns: Vec<String> = rows[0]
        .columns()
        .iter()
        .map(|c| c.name().to_string())
        .collect();

    let mut out_rows = Vec::with_capacity(rows.len());
    for row in rows {
        let mut vals = Vec::with_capacity(columns.len());
        for i in 0..columns.len() {
            vals.push(format_mysql_cell(row, i));
        }
        out_rows.push(vals);
    }

    QueryResult {
        columns,
        rows: out_rows,
        affected_rows: rows.len() as u64,
        elapsed_ms,
        is_select: true,
        has_more: false,
    }
}

fn format_mysql_cell(row: &MySqlRow, idx: usize) -> String {
    let Ok(raw) = row.try_get_raw(idx) else {
        return "ERR".to_string();
    };
    if raw.is_null() {
        return "NULL".to_string();
    }
    let type_info = raw.type_info();
    let type_name = type_info.name();
    match type_name {
        "BOOLEAN" | "TINYINT(1)" => row
            .try_get::<bool, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "TINYINT" | "SMALLINT" | "INT" | "MEDIUMINT" | "BIGINT" => row
            .try_get::<i64, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "TINYINT UNSIGNED" | "SMALLINT UNSIGNED" | "INT UNSIGNED" | "MEDIUMINT UNSIGNED"
        | "BIGINT UNSIGNED" => row
            .try_get::<u64, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "FLOAT" | "DOUBLE" => row
            .try_get::<f64, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "DECIMAL" | "NEWDECIMAL" => row
            .try_get::<Decimal, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "DATETIME" => row
            .try_get::<NaiveDateTime, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "TIMESTAMP" => row
            .try_get::<DateTime<Utc>, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "DATE" => row
            .try_get::<NaiveDate, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "BLOB" | "BINARY" | "VARBINARY" => row
            .try_get::<Vec<u8>, _>(idx)
            .map(|b| format!("<BLOB {} bytes>", b.len()))
            .unwrap_or_else(|_| "<BLOB>".to_string()),
        _ => row
            .try_get::<String, _>(idx)
            .unwrap_or_else(|_| format!("<{}>", type_name)),
    }
}
