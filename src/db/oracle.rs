// Oracle DB에 순수 Rust Thin 모드(TNS/TTC)로 접속해 메타데이터와 쿼리를 실행하는 드라이버

use crate::config::ConnectionProfile;
use crate::db::{
    is_select_like_query, ColumnInfo, DbDriver, IndexInfo, QueryResult, TableDetail, TableSummary,
};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub struct OracleDriver {
    conn: Arc<Mutex<oracledb::Connection>>,
    auto_commit: Arc<AtomicBool>,
}

impl OracleDriver {
    pub async fn connect(profile: &ConnectionProfile) -> Result<Self> {
        let profile = profile.clone();
        let conn = tokio::task::spawn_blocking(move || -> Result<oracledb::Connection> {
            let port = if profile.port == 0 { 1521 } else { profile.port };
            let connect_str = format!("{}:{}/{}", profile.host, port, profile.database);
            let config = oracledb::Config::default()
                .set_credentials(&profile.username, &profile.password)
                .set_connect_string(&connect_str)
                .with_context(|| format!("잘못된 Oracle 연결 문자열입니다: {}", connect_str))?;

            let conn = oracledb::connect(config).with_context(|| {
                format!(
                    "Oracle 접속 실패 ({} / 사용자: {})",
                    connect_str, profile.username
                )
            })?;
            Ok(conn)
        })
        .await
        .map_err(|e| anyhow!("Oracle 연결 작업 중단: {}", e))??;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            auto_commit: Arc::new(AtomicBool::new(true)),
        })
    }

    async fn run_blocking<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&oracledb::Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| anyhow!("Oracle 연결 잠금 획득 실패"))?;
            f(&guard)
        })
        .await
        .map_err(|e| anyhow!("Oracle 작업 실행 오류: {}", e))?
    }
}

#[async_trait]
impl DbDriver for OracleDriver {
    async fn ping(&self) -> Result<()> {
        self.run_blocking(|conn| {
            let row = conn
                .query_row("SELECT 1 FROM DUAL", &[])
                .context("Oracle 연결 확인 실패")?;
            let _: Option<i64> = row.get(0).ok().flatten();
            Ok(())
        })
        .await
    }

    async fn list_schemas(&self) -> Result<Vec<String>> {
        self.run_blocking(|conn| {
            let cursor = conn
                .query(
                    "SELECT USERNAME FROM ALL_USERS \
                     WHERE ORACLE_MAINTAINED = 'N' \
                     ORDER BY USERNAME",
                    &[],
                )
                .context("Oracle 스키마(사용자) 목록 조회 실패")?;

            let mut schemas = Vec::new();
            for row_res in cursor {
                let row = row_res?;
                if let Ok(Some(name)) = row.get::<Option<String>>(0) {
                    schemas.push(name);
                }
            }
            if schemas.is_empty() {
                if let Ok(row) = conn.query_row("SELECT USER FROM DUAL", &[]) {
                    if let Ok(Some(u)) = row.get::<Option<String>>(0) {
                        schemas.push(u);
                    }
                }
            }
            Ok(schemas)
        })
        .await
    }

    async fn list_tables(&self, schema: &str) -> Result<Vec<TableSummary>> {
        let schema_upper = schema.to_ascii_uppercase();
        let schema_orig = schema.to_string();
        self.run_blocking(move |conn| {
            let mut tables = Vec::new();

            let tbl_cursor = conn
                .query(
                    "SELECT TABLE_NAME FROM ALL_TABLES WHERE OWNER = :1 ORDER BY TABLE_NAME",
                    &[&schema_upper],
                )
                .context("Oracle 테이블 목록 조회 실패")?;
            for row_res in tbl_cursor {
                let row = row_res?;
                if let Ok(Some(name)) = row.get::<Option<String>>(0) {
                    tables.push(TableSummary {
                        schema: schema_orig.clone(),
                        name,
                        table_type: "TABLE".to_string(),
                    });
                }
            }

            if let Ok(view_cursor) = conn.query(
                "SELECT VIEW_NAME FROM ALL_VIEWS WHERE OWNER = :1 ORDER BY VIEW_NAME",
                &[&schema_upper],
            ) {
                for row_res in view_cursor {
                    let row = row_res?;
                    if let Ok(Some(name)) = row.get::<Option<String>>(0) {
                        tables.push(TableSummary {
                            schema: schema_orig.clone(),
                            name,
                            table_type: "VIEW".to_string(),
                        });
                    }
                }
            }

            Ok(tables)
        })
        .await
    }

    async fn describe_table(&self, schema: &str, table: &str) -> Result<TableDetail> {
        let owner = schema.to_ascii_uppercase();
        let table_name = table.to_ascii_uppercase();
        let schema_orig = schema.to_string();
        let table_orig = table.to_string();

        self.run_blocking(move |conn| {
            let pk_cursor = conn.query(
                "SELECT cols.COLUMN_NAME \
                 FROM ALL_CONSTRAINTS cons \
                 JOIN ALL_CONS_COLUMNS cols \
                   ON cons.OWNER = cols.OWNER \
                  AND cons.CONSTRAINT_NAME = cols.CONSTRAINT_NAME \
                 WHERE cons.OWNER = :1 \
                   AND cons.TABLE_NAME = :2 \
                   AND cons.CONSTRAINT_TYPE = 'P'",
                &[&owner, &table_name],
            )?;
            let mut pk_cols = Vec::new();
            for row_res in pk_cursor {
                let row = row_res?;
                if let Ok(Some(c)) = row.get::<Option<String>>(0) {
                    pk_cols.push(c);
                }
            }

            let col_cursor = conn
                .query(
                    "SELECT COLUMN_NAME, DATA_TYPE, DATA_LENGTH, DATA_PRECISION, DATA_SCALE, NULLABLE \
                     FROM ALL_TAB_COLUMNS \
                     WHERE OWNER = :1 AND TABLE_NAME = :2 \
                     ORDER BY COLUMN_ID",
                    &[&owner, &table_name],
                )
                .with_context(|| {
                    format!("Oracle 테이블 컬럼 조회 실패: {}.{}", schema_orig, table_orig)
                })?;

            let mut columns = Vec::new();
            for row_res in col_cursor {
                let row = row_res?;
                let name: String = row.get::<Option<String>>(0)?.unwrap_or_default();
                let base_type: String = row.get::<Option<String>>(1)?.unwrap_or_default();
                let len: Option<i64> = row.get(2).ok().flatten();
                let prec: Option<i64> = row.get(3).ok().flatten();
                let scale: Option<i64> = row.get(4).ok().flatten();
                let nullable_flag: String = row
                    .get::<Option<String>>(5)?
                    .unwrap_or_else(|| "Y".to_string());

                let data_type = match (prec, scale, len) {
                    (Some(p), Some(s), _) if s > 0 => format!("{}({},{})", base_type, p, s),
                    (Some(p), _, _) => format!("{}({})", base_type, p),
                    (None, None, Some(l)) if base_type.contains("CHAR") || base_type == "RAW" => {
                        format!("{}({})", base_type, l)
                    }
                    _ => base_type,
                };

                let is_pk = pk_cols.iter().any(|p| p == &name);
                columns.push(ColumnInfo {
                    name,
                    data_type,
                    nullable: nullable_flag == "Y",
                    is_pk,
                    default_value: None,
                });
            }

            let idx_cursor = conn.query(
                "SELECT i.INDEX_NAME, i.UNIQUENESS, ic.COLUMN_NAME \
                 FROM ALL_INDEXES i \
                 JOIN ALL_IND_COLUMNS ic \
                   ON i.OWNER = ic.INDEX_OWNER \
                  AND i.INDEX_NAME = ic.INDEX_NAME \
                 WHERE i.TABLE_OWNER = :1 AND i.TABLE_NAME = :2 \
                 ORDER BY i.INDEX_NAME, ic.COLUMN_POSITION",
                &[&owner, &table_name],
            )?;

            let mut grouped: BTreeMap<String, (bool, Vec<String>)> = BTreeMap::new();
            for row_res in idx_cursor {
                let row = row_res?;
                let idx_name: String = row.get::<Option<String>>(0)?.unwrap_or_default();
                let uniqueness: String = row.get::<Option<String>>(1)?.unwrap_or_default();
                let col_name: String = row.get::<Option<String>>(2)?.unwrap_or_default();
                let entry = grouped
                    .entry(idx_name)
                    .or_insert_with(|| (uniqueness == "UNIQUE", Vec::new()));
                entry.1.push(col_name);
            }

            let indexes = grouped
                .into_iter()
                .map(|(name, (is_unique, cols))| IndexInfo {
                    is_primary: name.starts_with("PK_") || name.contains("PK"),
                    name,
                    columns: cols,
                    is_unique,
                })
                .collect();

            Ok(TableDetail {
                schema: schema_orig,
                table: table_orig,
                columns,
                indexes,
            })
        })
        .await
    }

    async fn get_table_ddl(&self, schema: &str, table: &str) -> Result<String> {
        let owner = schema.to_ascii_uppercase();
        let table_name = table.to_ascii_uppercase();
        let ora_res = self
            .run_blocking(move |conn| {
                let row = conn.query_row(
                    "SELECT DBMS_METADATA.GET_DDL('TABLE', :1, :2) FROM DUAL",
                    &[&table_name, &owner],
                )?;
                let ddl: String = row.get::<Option<String>>(0)?.unwrap_or_default();
                Ok(ddl)
            })
            .await;

        if let Ok(ddl) = ora_res {
            let trimmed = ddl.trim();
            if !trimmed.is_empty() {
                return Ok(format!("{};\n", trimmed.trim_end_matches(';')));
            }
        }
        let detail = self.describe_table(schema, table).await?;
        Ok(crate::db::synthesize_ddl(&detail))
    }

    async fn execute_query(&self, sql: &str) -> Result<QueryResult> {
        let cleaned = sql.trim().trim_end_matches(';').trim().to_string();
        if cleaned.is_empty() {
            return Ok(QueryResult::empty_dml(0, 0));
        }

        let auto_commit = self.auto_commit.load(Ordering::Relaxed);
        self.run_blocking(move |conn| {
            let start = Instant::now();
            if is_select_like_query(&cleaned) {
                let cursor = conn
                    .query(&cleaned, &[])
                    .context("Oracle 쿼리 실행 실패")?;
                let columns: Vec<String> = cursor
                    .columns()
                    .iter()
                    .map(|c| c.name().to_string())
                    .collect();

                let mut rows = Vec::new();
                for row_res in cursor {
                    let row = row_res?;
                    let mut vals = Vec::with_capacity(columns.len());
                    for i in 0..columns.len() {
                        let val = format_oracle_cell(&row, i);
                        vals.push(val);
                    }
                    rows.push(vals);
                }
                let elapsed_ms = start.elapsed().as_millis();
                Ok(QueryResult {
                    affected_rows: rows.len() as u64,
                    columns,
                    rows,
                    elapsed_ms,
                    is_select: true,
                    has_more: false,
                })
            } else {
                let res = conn
                    .execute(&cleaned, &[])
                    .context("Oracle 명령 실행 실패")?;
                let affected = res.rows_affected();
                if auto_commit {
                    let _ = conn.commit();
                }
                let elapsed_ms = start.elapsed().as_millis();
                Ok(QueryResult::empty_dml(affected, elapsed_ms))
            }
        })
        .await
    }

    async fn set_auto_commit(&self, enabled: bool) -> Result<()> {
        let prev = self.auto_commit.swap(enabled, Ordering::Relaxed);
        if !prev && enabled {
            self.commit().await?;
        }
        Ok(())
    }

    async fn commit(&self) -> Result<()> {
        self.run_blocking(|conn| {
            conn.commit().context("Oracle COMMIT 실패")?;
            Ok(())
        })
        .await
    }

    async fn rollback(&self) -> Result<()> {
        self.run_blocking(|conn| {
            conn.rollback().context("Oracle ROLLBACK 실패")?;
            Ok(())
        })
        .await
    }

    async fn preview_table(&self, schema: &str, table: &str, limit: usize) -> Result<QueryResult> {
        let sql = format!(
            "SELECT * FROM {}.{} FETCH FIRST {} ROWS ONLY",
            quote_ident(schema),
            quote_ident(table),
            limit
        );
        self.execute_query(&sql).await
    }

    async fn explain_query(&self, sql: &str) -> Result<QueryResult> {
        let cleaned = sql.trim().trim_end_matches(';').trim().to_string();
        if cleaned.is_empty() {
            return Ok(QueryResult::empty_dml(0, 0));
        }
        self.run_blocking(move |conn| {
            let start = Instant::now();
            let plan_sql = format!("EXPLAIN PLAN FOR {}", cleaned);
            conn.execute(&plan_sql, &[])
                .context("Oracle EXPLAIN PLAN 실행 실패")?;

            let cursor = conn
                .query(
                    "SELECT PLAN_TABLE_OUTPUT FROM TABLE(DBMS_XPLAN.DISPLAY())",
                    &[],
                )
                .context("Oracle DBMS_XPLAN.DISPLAY 조회 실패")?;
            let columns: Vec<String> = cursor
                .columns()
                .iter()
                .map(|c| c.name().to_string())
                .collect();
            let mut rows = Vec::new();
            for row_res in cursor {
                let row = row_res?;
                let mut vals = Vec::with_capacity(columns.len());
                for i in 0..columns.len() {
                    vals.push(format_oracle_cell(&row, i));
                }
                rows.push(vals);
            }
            let elapsed_ms = start.elapsed().as_millis();
            Ok(QueryResult {
                affected_rows: rows.len() as u64,
                columns,
                rows,
                elapsed_ms,
                is_select: true,
                has_more: false,
            })
        })
        .await
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn format_oracle_cell(row: &oracledb::Row, idx: usize) -> String {
    match row.get::<Option<String>>(idx) {
        Ok(Some(s)) => s,
        Ok(None) => "NULL".to_string(),
        Err(_) => {
            if let Ok(Some(ts)) = row.get::<Option<oracledb::OracleTimestamp>>(idx) {
                ts.to_string()
            } else if let Ok(Some(num)) = row.get::<Option<oracledb::OracleNumber>>(idx) {
                num.to_string()
            } else if let Ok(Some(n)) = row.get::<Option<i64>>(idx) {
                n.to_string()
            } else if let Ok(Some(f)) = row.get::<Option<f64>>(idx) {
                f.to_string()
            } else if let Ok(Some(b)) = row.get::<Option<bool>>(idx) {
                b.to_string()
            } else if let Ok(Some(iv)) = row.get::<Option<oracledb::OracleIntervalDS>>(idx) {
                iv.to_string()
            } else if let Ok(Some(iv)) = row.get::<Option<oracledb::OracleIntervalYM>>(idx) {
                iv.to_string()
            } else if let Ok(Some(bytes)) = row.get::<Option<Vec<u8>>>(idx) {
                format!("<RAW {} bytes>", bytes.len())
            } else {
                "<DATA>".to_string()
            }
        }
    }
}
