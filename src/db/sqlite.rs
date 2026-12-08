// SQLite 데이터베이스 접속, 메타데이터 조회, 쿼리 실행을 담당하는 드라이버

use crate::config::ConnectionProfile;
use crate::db::{
    is_select_like_query, ColumnInfo, DbDriver, IndexInfo, QueryResult, TableDetail, TableSummary,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use sqlx::pool::PoolConnection;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow};
use sqlx::{Column, Row, Sqlite, SqlitePool, TypeInfo, ValueRef};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tokio::sync::Mutex;

pub struct SqliteDriver {
    pool: SqlitePool,
    auto_commit: AtomicBool,
    tx_conn: Mutex<Option<PoolConnection<Sqlite>>>,
}

impl SqliteDriver {
    pub async fn connect(profile: &ConnectionProfile) -> Result<Self> {
        let target = profile.database.trim();
        let conn_str = if target.is_empty() {
            ":memory:".to_string()
        } else if target.starts_with("sqlite:") {
            target.to_string()
        } else {
            format!("sqlite://{}", target)
        };

        let opts = SqliteConnectOptions::from_str(&conn_str)
            .with_context(|| format!("잘못된 SQLite 경로입니다: {}", target))?
            .create_if_missing(false);

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await
            .with_context(|| format!("SQLite 데이터베이스를 열 수 없습니다: {}", target))?;

        Ok(Self {
            pool,
            auto_commit: AtomicBool::new(true),
            tx_conn: Mutex::new(None),
        })
    }

    pub async fn from_pool(pool: SqlitePool) -> Self {
        Self {
            pool,
            auto_commit: AtomicBool::new(true),
            tx_conn: Mutex::new(None),
        }
    }
}

#[async_trait]
impl DbDriver for SqliteDriver {
    async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .context("SQLite 연결 확인 실패")?;
        Ok(())
    }

    async fn list_schemas(&self) -> Result<Vec<String>> {
        let rows = sqlx::query("PRAGMA database_list")
            .fetch_all(&self.pool)
            .await
            .context("SQLite 스키마 목록 조회 실패")?;
        let mut schemas = Vec::new();
        for r in rows {
            let name: String = r.try_get("name").unwrap_or_else(|_| "main".to_string());
            schemas.push(name);
        }
        if schemas.is_empty() {
            schemas.push("main".to_string());
        }
        Ok(schemas)
    }

    async fn list_tables(&self, schema: &str) -> Result<Vec<TableSummary>> {
        let escaped_schema = quote_ident(schema);
        let sql = format!(
            "SELECT name, type FROM {}.sqlite_master \
             WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' \
             ORDER BY type, name",
            escaped_schema
        );
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .context("SQLite 테이블 목록 조회 실패")?;

        let mut tables = Vec::with_capacity(rows.len());
        for r in rows {
            let name: String = r.try_get("name")?;
            let ttype: String = r.try_get("type")?;
            tables.push(TableSummary {
                schema: schema.to_string(),
                name,
                table_type: ttype.to_uppercase(),
            });
        }
        Ok(tables)
    }

    async fn describe_table(&self, schema: &str, table: &str) -> Result<TableDetail> {
        let s_ident = quote_ident(schema);
        let t_ident = quote_ident(table);

        let col_sql = format!("PRAGMA {}.table_info({})", s_ident, t_ident);
        let col_rows = sqlx::query(&col_sql)
            .fetch_all(&self.pool)
            .await
            .with_context(|| format!("테이블 컬럼 정보 조회 실패: {}.{}", schema, table))?;

        let mut columns = Vec::with_capacity(col_rows.len());
        for r in col_rows {
            let name: String = r.try_get("name")?;
            let data_type: String = r.try_get::<String, _>("type").unwrap_or_default();
            let notnull: i64 = r.try_get("notnull").unwrap_or(0);
            let pk: i64 = r.try_get("pk").unwrap_or(0);
            let dflt: Option<String> = r.try_get("dflt_value").ok().flatten();
            columns.push(ColumnInfo {
                name,
                data_type: if data_type.is_empty() {
                    "ANY".to_string()
                } else {
                    data_type
                },
                nullable: notnull == 0 && pk == 0,
                is_pk: pk > 0,
                default_value: dflt,
            });
        }

        let idx_list_sql = format!("PRAGMA {}.index_list({})", s_ident, t_ident);
        let idx_rows = sqlx::query(&idx_list_sql)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();

        let mut indexes = Vec::with_capacity(idx_rows.len());
        for ir in idx_rows {
            let idx_name: String = ir.try_get("name")?;
            let unique: i64 = ir.try_get("unique").unwrap_or(0);
            let origin: String = ir.try_get("origin").unwrap_or_default();

            let idx_info_sql = format!("PRAGMA {}.index_info({})", s_ident, quote_ident(&idx_name));
            let info_rows = sqlx::query(&idx_info_sql)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
            let mut idx_cols = Vec::new();
            for c in info_rows {
                if let Ok(Some(col_name)) = c.try_get::<Option<String>, _>("name") {
                    idx_cols.push(col_name);
                }
            }
            indexes.push(IndexInfo {
                name: idx_name,
                columns: idx_cols,
                is_unique: unique != 0,
                is_primary: origin == "pk",
            });
        }

        Ok(TableDetail {
            schema: schema.to_string(),
            table: table.to_string(),
            columns,
            indexes,
        })
    }

    async fn get_table_ddl(&self, schema: &str, table: &str) -> Result<String> {
        let s_ident = quote_ident(schema);
        let sql = format!(
            "SELECT sql FROM {}.sqlite_master WHERE name = ? AND sql IS NOT NULL",
            s_ident
        );
        let tbl_row = sqlx::query(&sql)
            .bind(table)
            .fetch_optional(&self.pool)
            .await
            .context("SQLite DDL 조회 실패")?;

        let mut ddl = if let Some(r) = tbl_row {
            let s: String = r.try_get("sql")?;
            format!("{};\n", s.trim_end_matches(';'))
        } else {
            let detail = self.describe_table(schema, table).await?;
            crate::db::synthesize_ddl(&detail)
        };

        let idx_sql = format!(
            "SELECT sql FROM {}.sqlite_master WHERE type = 'index' AND tbl_name = ? AND sql IS NOT NULL",
            s_ident
        );
        if let Ok(idx_rows) = sqlx::query(&idx_sql).bind(table).fetch_all(&self.pool).await {
            for r in idx_rows {
                if let Ok(s) = r.try_get::<String, _>("sql") {
                    ddl.push_str(&format!("\n{};\n", s.trim_end_matches(';')));
                }
            }
        }
        Ok(ddl)
    }

    async fn execute_query(&self, sql: &str) -> Result<QueryResult> {
        let start = Instant::now();
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            if is_select_like_query(sql) {
                let rows = sqlx::query(sql)
                    .fetch_all(&mut **conn)
                    .await
                    .context("SQLite 쿼리 실행 실패")?;
                let elapsed_ms = start.elapsed().as_millis();
                Ok(rows_to_result(&rows, elapsed_ms))
            } else {
                let res = sqlx::query(sql)
                    .execute(&mut **conn)
                    .await
                    .context("SQLite 명령 실행 실패")?;
                let elapsed_ms = start.elapsed().as_millis();
                Ok(QueryResult::empty_dml(res.rows_affected(), elapsed_ms))
            }
        } else if is_select_like_query(sql) {
            let rows = sqlx::query(sql)
                .fetch_all(&self.pool)
                .await
                .context("SQLite 쿼리 실행 실패")?;
            let elapsed_ms = start.elapsed().as_millis();
            Ok(rows_to_result(&rows, elapsed_ms))
        } else {
            let res = sqlx::query(sql)
                .execute(&self.pool)
                .await
                .context("SQLite 명령 실행 실패")?;
            let elapsed_ms = start.elapsed().as_millis();
            Ok(QueryResult::empty_dml(res.rows_affected(), elapsed_ms))
        }
    }

    async fn set_auto_commit(&self, enabled: bool) -> Result<()> {
        let prev = self.auto_commit.swap(enabled, Ordering::Relaxed);
        let mut guard = self.tx_conn.lock().await;
        if prev && !enabled {
            let mut conn = self.pool.acquire().await.context("SQLite 트랜잭션 연결 획득 실패")?;
            sqlx::query("BEGIN").execute(&mut *conn).await.context("SQLite BEGIN 실패")?;
            *guard = Some(conn);
        } else if !prev && enabled {
            if let Some(mut conn) = guard.take() {
                sqlx::query("COMMIT").execute(&mut *conn).await.context("SQLite COMMIT 실패")?;
            }
        }
        Ok(())
    }

    async fn commit(&self) -> Result<()> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            sqlx::query("COMMIT").execute(&mut **conn).await.context("SQLite COMMIT 실패")?;
            if !self.auto_commit.load(Ordering::Relaxed) {
                sqlx::query("BEGIN").execute(&mut **conn).await.context("SQLite BEGIN 실패")?;
            }
        }
        Ok(())
    }

    async fn rollback(&self) -> Result<()> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(conn) = guard.as_mut() {
            sqlx::query("ROLLBACK").execute(&mut **conn).await.context("SQLite ROLLBACK 실패")?;
            if !self.auto_commit.load(Ordering::Relaxed) {
                sqlx::query("BEGIN").execute(&mut **conn).await.context("SQLite BEGIN 실패")?;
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
        let explain_sql = format!("EXPLAIN QUERY PLAN {}", cleaned);
        self.execute_query(&explain_sql).await
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn rows_to_result(rows: &[SqliteRow], elapsed_ms: u128) -> QueryResult {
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
            vals.push(format_sqlite_cell(row, i));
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

fn format_sqlite_cell(row: &SqliteRow, idx: usize) -> String {
    let Ok(raw) = row.try_get_raw(idx) else {
        return "ERR".to_string();
    };
    if raw.is_null() {
        return "NULL".to_string();
    }
    let type_info = raw.type_info();
    let type_name = type_info.name();
    match type_name {
        "INTEGER" | "INT" => row
            .try_get::<i64, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "REAL" => row
            .try_get::<f64, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "BOOLEAN" => row
            .try_get::<bool, _>(idx)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "?".to_string()),
        "BLOB" => row
            .try_get::<Vec<u8>, _>(idx)
            .map(|b| format!("<BLOB {} bytes>", b.len()))
            .unwrap_or_else(|_| "<BLOB>".to_string()),
        _ => {
            if let Ok(s) = row.try_get::<String, _>(idx) {
                s
            } else if let Ok(v) = row.try_get::<i64, _>(idx) {
                v.to_string()
            } else if let Ok(v) = row.try_get::<f64, _>(idx) {
                v.to_string()
            } else if let Ok(b) = row.try_get::<Vec<u8>, _>(idx) {
                format!("<BLOB {} bytes>", b.len())
            } else {
                "?".to_string()
            }
        }
    }
}
