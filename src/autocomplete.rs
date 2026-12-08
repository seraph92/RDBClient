// SQL 에디터 커서 위치의 컨텍스트와 캐시된 스키마·테이블·컬럼 메타데이터를 기반으로 자동완성 후보를 생성하는 모듈

use crate::db::{ColumnInfo, TableSummary};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Table,
    Column,
    Keyword,
}

impl CompletionKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Table => "TBL",
            Self::Column => "COL",
            Self::Keyword => "KEY",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: String,
    pub kind: CompletionKind,
}

static SQL_KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "IN", "IS NULL", "IS NOT NULL", "ORDER BY",
    "GROUP BY", "HAVING", "INNER JOIN", "LEFT JOIN", "RIGHT JOIN", "ON", "AS", "DISTINCT",
    "LIMIT", "OFFSET", "COUNT", "SUM", "AVG", "MIN", "MAX", "CASE", "WHEN", "THEN", "ELSE", "END",
    "INSERT INTO", "VALUES", "UPDATE", "SET", "DELETE FROM", "UNION", "WITH", "ASC", "DESC",
];

pub fn suggest_completions(
    sql_before_cursor: &str,
    tables_by_schema: &HashMap<String, Vec<TableSummary>>,
    columns_by_table: &HashMap<String, Vec<ColumnInfo>>,
) -> (usize, Vec<CompletionItem>) {
    let raw_prefix = extract_prefix(sql_before_cursor);
    let aliases = extract_table_aliases(sql_before_cursor);
    let referenced_tables = extract_referenced_tables(sql_before_cursor);

    // 1. `alias.col_prefix`, `table.col_prefix`, 또는 `schema.table_prefix` 형태 처리
    if let Some((qual, sub_prefix)) = raw_prefix.rsplit_once('.') {
        let qual_lower = qual.to_ascii_lowercase();
        let target_table = aliases
            .get(&qual_lower)
            .map(|s| s.as_str())
            .unwrap_or(qual_lower.as_str());

        let mut items = Vec::new();
        let sub_lower = sub_prefix.to_ascii_lowercase();
        for (tbl_key, cols) in columns_by_table {
            let tbl_short = tbl_key
                .rsplit_once('.')
                .map(|(_, t)| t)
                .unwrap_or(tbl_key.as_str());
            if tbl_key.eq_ignore_ascii_case(target_table)
                || tbl_short.eq_ignore_ascii_case(target_table)
            {
                for c in cols {
                    if sub_lower.is_empty()
                        || c.name.to_ascii_lowercase().starts_with(&sub_lower)
                    {
                        items.push(CompletionItem {
                            label: c.name.clone(),
                            detail: format!("{} ({})", c.data_type, tbl_short),
                            kind: CompletionKind::Column,
                        });
                    }
                }
            }
        }
        // schema.table_prefix 형태도 지원
        for (schema, tables) in tables_by_schema {
            if schema.eq_ignore_ascii_case(&qual_lower) {
                for t in tables {
                    if sub_lower.is_empty() || t.name.to_ascii_lowercase().starts_with(&sub_lower) {
                        items.push(CompletionItem {
                            label: t.name.clone(),
                            detail: format!("{}.{} ({})", schema, t.name, t.table_type),
                            kind: CompletionKind::Table,
                        });
                    }
                }
            }
        }
        dedup_and_truncate(&mut items, 20);
        return (sub_prefix.chars().count(), items);
    }

    let prefix_lower = raw_prefix.to_ascii_lowercase();
    let prefix_len = raw_prefix.chars().count();
    let before_prefix = &sql_before_cursor[..sql_before_cursor.len() - raw_prefix.len()];
    let expect_table = is_table_context(before_prefix);

    let mut table_items = Vec::new();
    for (schema, tables) in tables_by_schema {
        for t in tables {
            if prefix_lower.is_empty() || t.name.to_ascii_lowercase().contains(&prefix_lower) {
                table_items.push(CompletionItem {
                    label: t.name.clone(),
                    detail: format!("{}.{} ({})", schema, t.name, t.table_type),
                    kind: CompletionKind::Table,
                });
            }
        }
    }
    table_items.sort_by(|a, b| {
        let a_starts = a.label.to_ascii_lowercase().starts_with(&prefix_lower);
        let b_starts = b.label.to_ascii_lowercase().starts_with(&prefix_lower);
        b_starts.cmp(&a_starts).then_with(|| a.label.cmp(&b.label))
    });

    let mut col_items = Vec::new();
    // 참조된 테이블의 컬럼을 우선 추가
    for (tbl_key, cols) in columns_by_table {
        let tbl_short = tbl_key
            .rsplit_once('.')
            .map(|(_, t)| t)
            .unwrap_or(tbl_key.as_str());
        let is_ref = referenced_tables.iter().any(|r| {
            r.eq_ignore_ascii_case(tbl_short) || r.eq_ignore_ascii_case(tbl_key)
        });
        if !referenced_tables.is_empty() && !is_ref {
            continue;
        }
        for c in cols {
            if prefix_lower.is_empty() || c.name.to_ascii_lowercase().contains(&prefix_lower) {
                col_items.push(CompletionItem {
                    label: c.name.clone(),
                    detail: format!("{} ({})", c.data_type, tbl_short),
                    kind: CompletionKind::Column,
                });
            }
        }
    }
    col_items.sort_by(|a, b| {
        let a_starts = a.label.to_ascii_lowercase().starts_with(&prefix_lower);
        let b_starts = b.label.to_ascii_lowercase().starts_with(&prefix_lower);
        b_starts.cmp(&a_starts).then_with(|| a.label.cmp(&b.label))
    });

    let mut kw_items = Vec::new();
    for &kw in SQL_KEYWORDS {
        if prefix_lower.is_empty() || kw.to_ascii_lowercase().starts_with(&prefix_lower) {
            kw_items.push(CompletionItem {
                label: kw.to_string(),
                detail: "SQL".to_string(),
                kind: CompletionKind::Keyword,
            });
        }
    }

    let mut combined = Vec::new();
    if expect_table {
        combined.extend(table_items);
        if !prefix_lower.is_empty() || combined.is_empty() {
            combined.extend(kw_items);
        }
        combined.extend(col_items);
    } else {
        combined.extend(col_items);
        combined.extend(table_items);
        combined.extend(kw_items);
    }

    dedup_and_truncate(&mut combined, 20);
    (prefix_len, combined)
}

fn extract_prefix(sql_before_cursor: &str) -> &str {
    let mut start = sql_before_cursor.len();
    for (idx, ch) in sql_before_cursor.char_indices().rev() {
        if ch.is_alphanumeric() || ch == '_' || ch == '.' {
            start = idx;
        } else {
            break;
        }
    }
    &sql_before_cursor[start..]
}

fn is_table_context(before_prefix: &str) -> bool {
    let words: Vec<String> = before_prefix
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_uppercase())
        .collect();
    matches!(
        words.last().map(|s| s.as_str()),
        Some("FROM" | "JOIN" | "INTO" | "UPDATE" | "TABLE" | "DESCRIBE" | "DESC")
    )
}

pub fn extract_referenced_tables(sql: &str) -> Vec<String> {
    extract_table_refs(sql)
        .into_iter()
        .map(|(tbl, _)| tbl)
        .collect()
}

fn extract_table_aliases(sql: &str) -> HashMap<String, String> {
    let mut aliases = HashMap::new();
    for (tbl, alias) in extract_table_refs(sql) {
        if let Some(a) = alias {
            aliases.insert(a.to_ascii_lowercase(), tbl);
        }
    }
    aliases
}

fn extract_table_refs(sql: &str) -> Vec<(String, Option<String>)> {
    let tokens = tokenize_sql_refs(sql);
    let mut refs = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let up = tokens[i].to_ascii_uppercase();
        if up == "FROM" {
            i += 1;
            while i < tokens.len() {
                let tok = &tokens[i];
                if tok == "," {
                    i += 1;
                    continue;
                }
                if tok == ";" || tok == ")" || is_clause_keyword(tok) {
                    break;
                }
                let short = tok.rsplit_once('.').map(|(_, t)| t).unwrap_or(tok).to_string();
                i += 1;
                let mut alias = None;
                if i < tokens.len() && tokens[i].eq_ignore_ascii_case("AS") {
                    i += 1;
                    if i < tokens.len()
                        && tokens[i] != ","
                        && tokens[i] != ";"
                        && tokens[i] != ")"
                        && !is_clause_keyword(&tokens[i])
                    {
                        alias = Some(tokens[i].clone());
                        i += 1;
                    }
                } else if i < tokens.len()
                    && tokens[i] != ","
                    && tokens[i] != ";"
                    && tokens[i] != ")"
                    && !is_clause_keyword(&tokens[i])
                {
                    alias = Some(tokens[i].clone());
                    i += 1;
                }
                refs.push((short, alias));
                if i < tokens.len() && tokens[i] == "," {
                    i += 1;
                    continue;
                }
                break;
            }
            continue;
        } else if matches!(up.as_str(), "JOIN" | "INTO" | "UPDATE") && i + 1 < tokens.len() {
            let tok = &tokens[i + 1];
            if tok != "," && tok != ";" && tok != "(" && !is_clause_keyword(tok) {
                let short = tok.rsplit_once('.').map(|(_, t)| t).unwrap_or(tok).to_string();
                let mut alias = None;
                if up != "INTO" {
                    if let Some(next) = tokens.get(i + 2) {
                        if next.eq_ignore_ascii_case("AS") {
                            if let Some(a) = tokens.get(i + 3) {
                                if a != "," && a != ";" && !is_clause_keyword(a) {
                                    alias = Some(a.clone());
                                }
                            }
                        } else if next != "," && next != ";" && !is_clause_keyword(next) {
                            alias = Some(next.clone());
                        }
                    }
                }
                refs.push((short, alias));
            }
        }
        i += 1;
    }
    refs
}

fn tokenize_sql_refs(sql: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in sql.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '.' {
            cur.push(ch);
        } else {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            if matches!(ch, ',' | ';' | '(' | ')') {
                tokens.push(ch.to_string());
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn is_clause_keyword(w: &str) -> bool {
    matches!(
        w.to_ascii_uppercase().as_str(),
        "WHERE" | "ON" | "JOIN" | "INNER" | "LEFT" | "RIGHT" | "FULL" | "CROSS" | "GROUP"
            | "ORDER" | "HAVING" | "LIMIT" | "OFFSET" | "UNION" | "SET" | "VALUES"
    )
}

fn dedup_and_truncate(items: &mut Vec<CompletionItem>, max: usize) {
    let mut seen = HashSet::new();
    items.retain(|item| {
        let key = (item.label.to_ascii_lowercase(), item.kind.tag());
        seen.insert(key)
    });
    items.truncate(max);
}
