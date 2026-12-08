// 모든 데이터베이스 드라이버가 구현해야 하는 공통 트레이트와 메타데이터·결과 모델을 정의하는 모듈

pub mod mysql;
pub mod oracle;
pub mod postgres;
pub mod sqlite;

use crate::config::{ConnectionProfile, DatabaseKind};
use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct TableSummary {
    pub schema: String,
    pub name: String,
    pub table_type: String,
}

#[derive(Debug, Clone)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub is_pk: bool,
    pub default_value: Option<String>,
}

#[derive(Debug, Clone)]
pub struct IndexInfo {
    pub name: String,
    pub columns: Vec<String>,
    pub is_unique: bool,
    pub is_primary: bool,
}

#[derive(Debug, Clone)]
pub struct TableDetail {
    pub schema: String,
    pub table: String,
    pub columns: Vec<ColumnInfo>,
    pub indexes: Vec<IndexInfo>,
}

#[derive(Debug, Clone)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub affected_rows: u64,
    pub elapsed_ms: u128,
    pub is_select: bool,
    pub has_more: bool,
}

impl QueryResult {
    pub fn empty_dml(affected_rows: u64, elapsed_ms: u128) -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows,
            elapsed_ms,
            is_select: false,
            has_more: false,
        }
    }
}

#[async_trait]
pub trait DbDriver: Send + Sync {
    async fn ping(&self) -> Result<()>;
    async fn list_schemas(&self) -> Result<Vec<String>>;
    async fn list_tables(&self, schema: &str) -> Result<Vec<TableSummary>>;
    async fn describe_table(&self, schema: &str, table: &str) -> Result<TableDetail>;
    async fn get_table_ddl(&self, schema: &str, table: &str) -> Result<String> {
        let detail = self.describe_table(schema, table).await?;
        Ok(synthesize_ddl(&detail))
    }
    async fn execute_query(&self, sql: &str) -> Result<QueryResult>;
    async fn explain_query(&self, sql: &str) -> Result<QueryResult>;
    async fn preview_table(&self, schema: &str, table: &str, limit: usize) -> Result<QueryResult>;
    async fn set_auto_commit(&self, _enabled: bool) -> Result<()> {
        Ok(())
    }
    async fn commit(&self) -> Result<()> {
        Ok(())
    }
    async fn rollback(&self) -> Result<()> {
        Ok(())
    }
}

pub async fn connect_driver(profile: &ConnectionProfile) -> Result<Arc<dyn DbDriver>> {
    match profile.kind {
        DatabaseKind::Postgres => {
            let driver = postgres::PostgresDriver::connect(profile).await?;
            Ok(Arc::new(driver))
        }
        DatabaseKind::Mysql => {
            let driver = mysql::MysqlDriver::connect(profile).await?;
            Ok(Arc::new(driver))
        }
        DatabaseKind::Sqlite => {
            let driver = sqlite::SqliteDriver::connect(profile).await?;
            Ok(Arc::new(driver))
        }
        DatabaseKind::Oracle => {
            let driver = oracle::OracleDriver::connect(profile).await?;
            Ok(Arc::new(driver))
        }
    }
}

pub fn synthesize_ddl(detail: &TableDetail) -> String {
    let mut out = format!("CREATE TABLE \"{}\".\"{}\" (\n", detail.schema, detail.table);
    let mut pk_cols = Vec::new();
    for (i, c) in detail.columns.iter().enumerate() {
        let mut line = format!("  \"{}\" {}", c.name, c.data_type);
        if let Some(def) = &c.default_value {
            line.push_str(&format!(" DEFAULT {}", def));
        }
        if !c.nullable {
            line.push_str(" NOT NULL");
        }
        if c.is_pk {
            pk_cols.push(format!("\"{}\"", c.name));
        }
        let has_more = i + 1 < detail.columns.len() || !pk_cols.is_empty();
        if has_more {
            line.push(',');
        }
        out.push_str(&line);
        out.push('\n');
    }
    if !pk_cols.is_empty() {
        out.push_str(&format!("  PRIMARY KEY ({})\n", pk_cols.join(", ")));
    }
    out.push_str(");\n");

    for idx in &detail.indexes {
        if idx.is_primary {
            continue;
        }
        let uniq = if idx.is_unique { "UNIQUE " } else { "" };
        let cols: Vec<String> = idx.columns.iter().map(|c| format!("\"{}\"", c)).collect();
        out.push_str(&format!(
            "\nCREATE {}INDEX \"{}\" ON \"{}\".\"{}\" ({});\n",
            uniq,
            idx.name,
            detail.schema,
            detail.table,
            cols.join(", ")
        ));
    }
    out
}

pub fn is_select_like_query(sql: &str) -> bool {
    let trimmed = strip_leading_comments(sql).to_ascii_uppercase();
    trimmed.starts_with("SELECT")
        || trimmed.starts_with("WITH")
        || trimmed.starts_with("SHOW")
        || trimmed.starts_with("PRAGMA")
        || trimmed.starts_with("EXPLAIN")
        || trimmed.starts_with("DESC")
        || trimmed.starts_with("DESCRIBE")
}

pub fn build_paged_query(
    kind: DatabaseKind,
    sql: &str,
    page: usize,
    page_size: usize,
) -> Option<String> {
    let cleaned = sql.trim().trim_end_matches(';').trim();
    if cleaned.is_empty() || page_size == 0 {
        return None;
    }
    let upper = strip_leading_comments(cleaned).to_ascii_uppercase();
    if !(upper.starts_with("SELECT") || upper.starts_with("WITH")) {
        return None;
    }
    if upper.contains(" LIMIT ")
        || upper.contains(" OFFSET ")
        || upper.contains(" FETCH FIRST ")
        || upper.contains(" FETCH NEXT ")
    {
        return None;
    }

    let offset = page * page_size;
    let fetch_limit = page_size + 1;
    let paged = match kind {
        DatabaseKind::Postgres | DatabaseKind::Mysql | DatabaseKind::Sqlite => {
            format!("{} LIMIT {} OFFSET {}", cleaned, fetch_limit, offset)
        }
        DatabaseKind::Oracle => {
            format!(
                "{} OFFSET {} ROWS FETCH NEXT {} ROWS ONLY",
                cleaned, offset, fetch_limit
            )
        }
    };
    Some(paged)
}

pub fn is_destructive_query(sql: &str) -> Option<&'static str> {
    let upper = strip_leading_comments(sql).to_ascii_uppercase();
    if upper.starts_with("DROP ") {
        return Some("DROP 구문은 테이블이나 데이터를 영구 삭제합니다.");
    }
    if upper.starts_with("TRUNCATE ") {
        return Some("TRUNCATE 구문은 테이블의 모든 데이터를 삭제합니다.");
    }
    if upper.starts_with("DELETE ") && !upper.contains(" WHERE ") {
        return Some("WHERE 조건이 없는 DELETE 구문은 전체 행을 삭제합니다.");
    }
    None
}

fn strip_leading_comments(sql: &str) -> &str {
    let mut s = sql.trim_start();
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            if let Some(pos) = rest.find('\n') {
                s = rest[pos + 1..].trim_start();
            } else {
                return "";
            }
        } else if let Some(rest) = s.strip_prefix("/*") {
            if let Some(pos) = rest.find("*/") {
                s = rest[pos + 2..].trim_start();
            } else {
                return "";
            }
        } else {
            break;
        }
    }
    s
}
