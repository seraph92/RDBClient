// PostgreSQL 데이터베이스 접속, 메타데이터 조회, 쿼리 실행을 담당하는 드라이버

use crate::config::ConnectionProfile;
use crate::db::{
    is_select_like_query, ColumnInfo, DbDriver, IndexInfo, QueryResult, TableDetail, TableSummary,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use rust_decimal::Decimal;
use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgRow};
use sqlx::{Column, PgPool, Postgres, Row, TypeInfo, ValueRef};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub struct PostgresDriver {
    pool: PgPool,
    auto_commit: AtomicBool,
    tx_conn: Mutex<Option<PoolConnection<Postgres>>>,
}

impl PostgresDriver {
    pub async fn connect(profile: &ConnectionProfile) -> Result<Self> {
        let port = if profile.port == 0 { 5432 } else { profile.port };
        let opts = PgConnectOptions::new()
            .host(&profile.host)
            .port(port)
            .database(&profile.database)
            .username(&profile.username)
            .password(&profile.password);

        let pool = PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(opts)
            .await
            .with_context(|| {
                format!(
                    "PostgreSQL 접속 실패 ({}:{} / DB: {})",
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
impl DbDriver for PostgresDriver {
    async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .context("PostgreSQL 연결 확인 실패")?;
        Ok(())
    }

    async fn list_schemas(&self) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT schema_name FROM information_schema.schemata \
             WHERE schema_name NOT LIKE 'pg_%' AND schema_name <> 'information_schema' \
             ORDER BY schema_name",
        )
        .fetch_all(&self.pool)
        .await
        .context("PostgreSQL 스키마 목록 조회 실패")?;

        let mut schemas = Vec::with_capacity(rows.len());
        for r in rows {
            schemas.push(r.try_get("schema_name")?);
        }
        Ok(schemas)
    }

    async fn list_tables(&self, schema: &str) -> Result<Vec<TableSummary>> {
        let rows = sqlx::query(
            "SELECT table_name, table_type FROM information_schema.tables \
             WHERE table_schema = $1 \
             ORDER BY table_type, table_name",
        )
        .bind(schema)
        .fetch_all(&self.pool)
        .await
        .context("PostgreSQL 테이블 목록 조회 실패")?;

        let mut tables = Vec::with_capacity(rows.len());
        for r in rows {
            let name: String = r.try_get("table_name")?;
            let raw_type: String = r.try_get("table_type")?;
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
            "SELECT c.column_name, c.data_type, c.is_nullable, c.column_default, \
             EXISTS ( \
               SELECT 1 FROM information_schema.table_constraints tc \
               JOIN information_schema.key_column_usage kcu \
                 ON tc.constraint_name = kcu.constraint_name \
                AND tc.table_schema = kcu.table_schema \
               WHERE tc.table_schema = c.table_schema \
                 AND tc.table_name = c.table_name \
                 AND tc.constraint_type = 'PRIMARY KEY' \
                 AND kcu.column_name = c.column_name \
             ) AS is_pk \
             FROM information_schema.columns c \
             WHERE c.table_schema = $1 AND c.table_name = $2 \
             ORDER BY c.ordinal_position",
        )
        .bind(schema)
        .bind(table)
        .fetch_all(&self.pool)
        .await
        .with_context(|| format!("PostgreSQL 테이블 구조 조회 실패: {}.{}", schema, table))?;

        let mut columns = Vec::with_capacity(col_rows.len());
        for r in col_rows {
            let name: String = r.try_get("column_name")?;
            let data_type: String = r.try_get("data_type")?;
            let is_nullable: String = r.try_get("is_nullable")?;
            let default_value: Option<String> = r.try_get("column_default").ok().flatten();
            let is_pk: bool = r.try_get("is_pk").unwrap_or(false);
            columns.push(ColumnInfo {
                name,
                data_type,
                nullable: is_nullable == "YES",
                is_pk,
                default_value,
            });
        }

        let idx_rows = sqlx::query(
            "SELECT indexname, indexdef FROM pg_indexes \
             WHERE schemaname = $1 AND tablename = $2 \
             ORDER BY indexname",
        )
        .bind(schema)
        .bind(table)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let mut indexes = Vec::with_capacity(idx_rows.len());
        for r in idx_rows {
            let name: String = r.try_get("indexname")?;
            let indexdef: String = r.try_get("indexdef")?;
            let is_unique = indexdef.to_ascii_uppercase().contains("UNIQUE INDEX");
            let is_primary = name.ends_with("_pkey");
            let cols = extract_paren_cols(&indexdef);
            indexes.push(IndexInfo {
                name,
                columns: cols,
                is_unique,
                is_primary,
            });
        }

        Ok(TableDetail {
            schema: schema.to_string(),
            table: table.to_string(),
            columns,
            indexes,
        })
    }

    async fn execute_query(&self, sql: &str) -> Result<QueryResult> {
        let start = Instant::now();
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            if is_select_like_query(sql) {
                let rows = sqlx::query(sql)
                    .fetch_all(&mut **conn)
                    .await
                    .context("PostgreSQL 쿼리 실행 실패")?;
                let elapsed_ms = start.elapsed().as_millis();
                Ok(rows_to_result(&rows, elapsed_ms))
            } else {
                let res = sqlx::query(sql)
                    .execute(&mut **conn)
                    .await
                    .context("PostgreSQL 명령 실행 실패")?;
                let elapsed_ms = start.elapsed().as_millis();
                Ok(QueryResult::empty_dml(res.rows_affected(), elapsed_ms))
            }
        } else if is_select_like_query(sql) {
            let rows = sqlx::query(sql)
                .fetch_all(&self.pool)
                .await
                .context("PostgreSQL 쿼리 실행 실패")?;
            let elapsed_ms = start.elapsed().as_millis();
            Ok(rows_to_result(&rows, elapsed_ms))
        } else {
            let res = sqlx::query(sql)
                .execute(&self.pool)
                .await
                .context("PostgreSQL 명령 실행 실패")?;
            let elapsed_ms = start.elapsed().as_millis();
            Ok(QueryResult::empty_dml(res.rows_affected(), elapsed_ms))
        }
    }

    async fn set_auto_commit(&self, enabled: bool) -> Result<()> {
        let prev = self.auto_commit.swap(enabled, Ordering::Relaxed);
        let mut guard = self.tx_conn.lock().await;
        if prev && !enabled {
            let mut conn = self.pool.acquire().await.context("PostgreSQL 트랜잭션 연결 획득 실패")?;
            sqlx::query("BEGIN").execute(&mut *conn).await.context("PostgreSQL BEGIN 실패")?;
            *guard = Some(conn);
        } else if !prev && enabled {
            if let Some(mut conn) = guard.take() {
                sqlx::query("COMMIT").execute(&mut *conn).await.context("PostgreSQL COMMIT 실패")?;
            }
        }
        Ok(())
    }

    async fn commit(&self) -> Result<()> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            sqlx::query("COMMIT").execute(&mut **conn).await.context("PostgreSQL COMMIT 실패")?;
            if !self.auto_commit.load(Ordering::Relaxed) {
                sqlx::query("BEGIN").execute(&mut **conn).await.context("PostgreSQL BEGIN 실패")?;
            }
        }
        Ok(())
    }

    async fn rollback(&self) -> Result<()> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            sqlx::query("ROLLBACK").execute(&mut **conn).await.context("PostgreSQL ROLLBACK 실패")?;
            if !self.auto_commit.load(Ordering::Relaxed) {
                sqlx::query("BEGIN").execute(&mut **conn).await.context("PostgreSQL BEGIN 실패")?;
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
        let explain_sql = if is_select_like_query(cleaned) {
            format!("EXPLAIN (ANALYZE, BUFFERS) {}", cleaned)
        } else {
            format!("EXPLAIN {}", cleaned)
        };
        self.execute_query(&explain_sql).await
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn extract_paren_cols(indexdef: &str) -> Vec<String> {
    if let (Some(start), Some(end)) = (indexdef.rfind('('), indexdef.rfind(')')) {
        if start < end {
            return indexdef[start + 1..end]
                .split(',')
                .map(|s| s.trim().to_string())
                .collect();
        }
    }
    Vec::new()
}

fn rows_to_result(rows: &[PgRow], elapsed_ms: u128) -> QueryResult {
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
            vals.push(format_pg_cell(row, i));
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

fn format_pg_cell(row: &PgRow, idx: usize) -> String {
    let Ok(raw) = row.try_get_raw(idx) else {
        return "ERR".to_string();
    };
    if raw.is_null() {
        return "NULL".to_string();
    }
    let type_info = raw.type_info();
    let type_name = type_info.name();
    match type_name {
        "BOOL" => row
            .try_get::<bool, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "INT2" => row
            .try_get::<i16, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "INT4" => row
            .try_get::<i32, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "INT8" => row
            .try_get::<i64, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "FLOAT4" => row
            .try_get::<f32, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "FLOAT8" => row
            .try_get::<f64, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "NUMERIC" => row
            .try_get::<Decimal, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "TIMESTAMP" => row
            .try_get::<NaiveDateTime, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "TIMESTAMPTZ" => row
            .try_get::<DateTime<Utc>, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "DATE" => row
            .try_get::<NaiveDate, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "UUID" => row
            .try_get::<uuid::Uuid, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "JSON" | "JSONB" => row
            .try_get::<serde_json::Value, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "BYTEA" => row
            .try_get::<Vec<u8>, _>(idx)
            .map(|b| format!("<BYTEA {} bytes>", b.len()))
            .unwrap_or_else(|_| "<BYTEA>".to_string()),
        _ => row
            .try_get::<String, _>(idx)
            .unwrap_or_else(|_| format!("<{}>", type_name)),
    }
}
