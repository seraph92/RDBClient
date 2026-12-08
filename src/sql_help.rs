// 각 데이터베이스(Oracle, PostgreSQL, MySQL, SQLite)별 SQL 문법·특수 함수 도움말 및 검색을 제공하는 모듈

use crate::config::{DatabaseKind, Language};

#[derive(Debug, Clone)]
pub struct SqlHelpEntry {
    pub db: Option<DatabaseKind>, // None이면 모든 DB 공통 ANSI SQL
    pub category: &'static str,
    pub keyword: &'static str,
    pub signature: &'static str,
    pub desc_ko: &'static str,
    pub desc_en: &'static str,
    pub example: &'static str,
}

impl SqlHelpEntry {
    pub fn db_tag(&self) -> &'static str {
        match self.db {
            Some(k) => k.short_tag(),
            None => "SQL",
        }
    }

    pub fn desc(&self, lang: Language) -> &'static str {
        match lang {
            Language::Ko => self.desc_ko,
            Language::En => self.desc_en,
        }
    }
}

pub fn search_sql_help(
    current_db: Option<DatabaseKind>,
    all_dbs: bool,
    query: &str,
) -> Vec<&'static SqlHelpEntry> {
    let q = query.trim().to_lowercase();
    ENTRIES
        .iter()
        .filter(|e| {
            if !all_dbs {
                if let Some(cur) = current_db {
                    if let Some(entry_db) = e.db {
                        if entry_db != cur {
                            return false;
                        }
                    }
                }
            }
            if q.is_empty() {
                return true;
            }
            e.keyword.to_lowercase().contains(&q)
                || e.category.to_lowercase().contains(&q)
                || e.signature.to_lowercase().contains(&q)
                || e.desc_ko.to_lowercase().contains(&q)
                || e.desc_en.to_lowercase().contains(&q)
                || e.example.to_lowercase().contains(&q)
                || e.db_tag().to_lowercase().contains(&q)
        })
        .collect()
}

static ENTRIES: &[SqlHelpEntry] = &[
    // ── 공통 SQL ──
    SqlHelpEntry {
        db: None,
        category: "조회",
        keyword: "SELECT / WHERE / ORDER BY",
        signature: "SELECT col1, col2 FROM table WHERE cond ORDER BY col1 DESC",
        desc_ko: "기본 데이터 조회 및 조건 필터링, 정렬 구문입니다.",
        desc_en: "Basic query to select, filter, and sort rows.",
        example: "SELECT id, name\nFROM users\nWHERE active = 1\nORDER BY id DESC;",
    },
    SqlHelpEntry {
        db: None,
        category: "조인",
        keyword: "INNER JOIN / LEFT JOIN",
        signature: "SELECT ... FROM a LEFT JOIN b ON a.id = b.a_id",
        desc_ko: "두 테이블을 조건에 맞게 결합합니다. LEFT JOIN은 왼쪽 테이블을 모두 유지합니다.",
        desc_en: "Combine rows from two tables; LEFT JOIN keeps all left rows.",
        example: "SELECT u.id, u.name, o.total\nFROM users u\nLEFT JOIN orders o ON u.id = o.user_id;",
    },
    SqlHelpEntry {
        db: None,
        category: "집계",
        keyword: "GROUP BY / HAVING",
        signature: "SELECT col, COUNT(*) FROM t GROUP BY col HAVING COUNT(*) > 1",
        desc_ko: "그룹별 집계(COUNT, SUM, AVG, MIN, MAX) 후 HAVING으로 그룹 조건을 필터링합니다.",
        desc_en: "Aggregate rows by group and filter groups with HAVING.",
        example: "SELECT dept_id, COUNT(*) AS cnt\nFROM employees\nGROUP BY dept_id\nHAVING COUNT(*) >= 5;",
    },
    SqlHelpEntry {
        db: None,
        category: "서브쿼리",
        keyword: "WITH (CTE)",
        signature: "WITH cte AS (SELECT ...) SELECT * FROM cte",
        desc_ko: "공통 테이블 식(CTE)을 정의해 복잡한 쿼리를 단계별로 읽기 쉽게 작성합니다.",
        desc_en: "Define a Common Table Expression (CTE) for readable subqueries.",
        example: "WITH recent AS (\n  SELECT * FROM orders WHERE amount > 100\n)\nSELECT * FROM recent;",
    },
    SqlHelpEntry {
        db: None,
        category: "윈도우",
        keyword: "ROW_NUMBER() / RANK() OVER",
        signature: "ROW_NUMBER() OVER (PARTITION BY dept ORDER BY salary DESC)",
        desc_ko: "그룹 내 순위나 행 번호를 계산하는 윈도우 함수입니다.",
        desc_en: "Window function to assign row numbers or ranks per partition.",
        example: "SELECT id, dept_id,\n  ROW_NUMBER() OVER (PARTITION BY dept_id ORDER BY salary DESC) AS rn\nFROM employees;",
    },
    SqlHelpEntry {
        db: None,
        category: "조건식",
        keyword: "CASE WHEN ... THEN ... END",
        signature: "CASE WHEN cond THEN val1 ELSE val2 END",
        desc_ko: "조건에 따라 다른 값을 반환하는 표준 SQL 분기문입니다.",
        desc_en: "Standard conditional expression returning values by condition.",
        example: "SELECT name,\n  CASE WHEN score >= 90 THEN 'A' ELSE 'B' END AS grade\nFROM students;",
    },
    SqlHelpEntry {
        db: None,
        category: "DML",
        keyword: "INSERT / UPDATE / DELETE",
        signature: "UPDATE table SET col = val WHERE id = 1",
        desc_ko: "데이터를 추가·수정·삭제합니다. UPDATE/DELETE에는 반드시 WHERE 조건을 확인하세요.",
        desc_en: "Insert, update, or delete rows. Always check WHERE before running.",
        example: "UPDATE users\nSET status = 'INACTIVE'\nWHERE last_login < '2025-01-01';",
    },

    // ── Oracle ──
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "조인",
        keyword: "Oracle JOIN / (+) Outer Join",
        signature: "FROM a, b WHERE a.id = b.a_id(+)  |  FROM a LEFT JOIN b ON a.id = b.a_id",
        desc_ko: "Oracle 전통 (+) 외부 조인(없는 쪽에 (+))과 ANSI JOIN 문법입니다. Oracle에서는 테이블 별칭에 AS를 쓰지 않습니다.",
        desc_en: "Oracle legacy (+) outer join (place (+) on optional side) and ANSI JOIN. Do not use AS for table aliases in Oracle.",
        example: "-- ANSI JOIN (권장, 테이블 별칭에 AS 생략)\nSELECT u.id, u.name, o.total\nFROM users u\nLEFT OUTER JOIN orders o ON u.id = o.user_id;\n\n-- Oracle 전통 (+) Left Outer Join\nSELECT u.id, u.name, o.total\nFROM users u, orders o\nWHERE u.id = o.user_id(+);",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "NULL 처리",
        keyword: "NVL / NVL2",
        signature: "NVL(expr1, expr2)  |  NVL2(expr1, not_null_val, null_val)",
        desc_ko: "Oracle 전용 NULL 치환 함수입니다. NVL은 NULL일 때 대체값을 반환합니다.",
        desc_en: "Oracle NULL-handling: NVL replaces NULL; NVL2 branches on NULL vs non-NULL.",
        example: "SELECT NVL(nickname, '미지정'), NVL2(phone, '등록', '미등록')\nFROM users;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "조건식",
        keyword: "DECODE",
        signature: "DECODE(expr, val1, res1, val2, res2, default)",
        desc_ko: "Oracle의 간결한 조건 분기 함수입니다(CASE WHEN과 유사).",
        desc_en: "Oracle shorthand conditional function (similar to CASE WHEN).",
        example: "SELECT DECODE(status, 'A', '활성', 'D', '삭제', '기타')\nFROM users;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "날짜/변환",
        keyword: "TO_CHAR / TO_DATE / TO_TIMESTAMP",
        signature: "TO_CHAR(dt, 'YYYY-MM-DD HH24:MI:SS')  |  TO_DATE(str, 'YYYY-MM-DD')",
        desc_ko: "Oracle 날짜·숫자 포맷 변환 함수입니다. 분은 MI, 24시는 HH24를 사용합니다.",
        desc_en: "Oracle date/string conversion. Use MI for minutes and HH24 for 24h.",
        example: "SELECT TO_CHAR(SYSDATE, 'YYYY-MM-DD HH24:MI:SS')\nFROM DUAL;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "날짜",
        keyword: "SYSDATE / SYSTIMESTAMP / DUAL",
        signature: "SELECT SYSDATE, SYSTIMESTAMP FROM DUAL",
        desc_ko: "Oracle 현재 날짜/시각 조회 및 더미 테이블 DUAL 사용 예시입니다.",
        desc_en: "Get current Oracle date/timestamp using the DUAL dummy table.",
        example: "SELECT SYSDATE, SYSTIMESTAMP\nFROM DUAL;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "페이징",
        keyword: "OFFSET ... FETCH NEXT / ROWNUM",
        signature: "OFFSET 0 ROWS FETCH NEXT 20 ROWS ONLY",
        desc_ko: "Oracle 12c+ 표준 페이징 문법 및 구버전 ROWNUM 제한 방식입니다.",
        desc_en: "Oracle 12c+ standard pagination and legacy ROWNUM limit.",
        example: "SELECT id, name\nFROM users\nORDER BY id DESC\nOFFSET 0 ROWS FETCH NEXT 20 ROWS ONLY;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "문자열 집계",
        keyword: "LISTAGG",
        signature: "LISTAGG(col, ',') WITHIN GROUP (ORDER BY col)",
        desc_ko: "Oracle에서 여러 행의 문자열을 구분자로 합치는 함수입니다.",
        desc_en: "Concatenate column values across rows in Oracle.",
        example: "SELECT dept_id,\n  LISTAGG(name, ', ') WITHIN GROUP (ORDER BY name) AS members\nFROM employees\nGROUP BY dept_id;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "UPSERT",
        keyword: "MERGE INTO",
        signature: "MERGE INTO target t USING src s ON (t.id = s.id) WHEN MATCHED ...",
        desc_ko: "Oracle에서 조건에 따라 UPDATE 또는 INSERT를 한 번에 수행합니다.",
        desc_en: "Oracle UPSERT statement: update on match, insert otherwise.",
        example: "MERGE INTO users t\nUSING (SELECT 1 AS id, 'Alice' AS name FROM DUAL) s\nON (t.id = s.id)\nWHEN MATCHED THEN UPDATE SET t.name = s.name\nWHEN NOT MATCHED THEN INSERT (id, name) VALUES (s.id, s.name);",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Oracle),
        category: "계층 쿼리",
        keyword: "CONNECT BY PRIOR / START WITH",
        signature: "START WITH parent_id IS NULL CONNECT BY PRIOR id = parent_id",
        desc_ko: "Oracle 전용 트리/계층 구조 조회 구문입니다(LEVEL 가상 컬럼 지원).",
        desc_en: "Oracle hierarchical query using START WITH, CONNECT BY, and LEVEL.",
        example: "SELECT LEVEL, id, parent_id, name\nFROM categories\nSTART WITH parent_id IS NULL\nCONNECT BY PRIOR id = parent_id;",
    },

    // ── PostgreSQL ──
    SqlHelpEntry {
        db: Some(DatabaseKind::Postgres),
        category: "검색/대소문자",
        keyword: "ILIKE / COALESCE",
        signature: "WHERE name ILIKE '%alice%'  |  COALESCE(col, 'default')",
        desc_ko: "ILIKE는 대소문자를 구분하지 않는 LIKE 검색이며, COALESCE는 NULL을 치환합니다.",
        desc_en: "ILIKE performs case-insensitive pattern matching; COALESCE replaces NULL.",
        example: "SELECT id, COALESCE(nickname, name) AS display_name\nFROM users\nWHERE email ILIKE '%@example.com';",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Postgres),
        category: "문자열 집계",
        keyword: "STRING_AGG",
        signature: "STRING_AGG(col, ', ' ORDER BY col)",
        desc_ko: "PostgreSQL에서 여러 행의 문자열을 구분자로 연결합니다.",
        desc_en: "Concatenate strings across rows in PostgreSQL.",
        example: "SELECT dept_id, STRING_AGG(name, ', ' ORDER BY name) AS members\nFROM employees\nGROUP BY dept_id;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Postgres),
        category: "JSONB",
        keyword: "JSONB (->> / -> / @>)",
        signature: "data->>'key'  |  data @> '{\"active\": true}'",
        desc_ko: "PostgreSQL JSONB 필드 추출(->> 텍스트, -> JSON) 및 포함 연산(@>)입니다.",
        desc_en: "Extract JSONB fields (->> text, -> json) and containment (@>).",
        example: "SELECT id, payload->>'status' AS status\nFROM events\nWHERE payload @> '{\"type\": \"login\"}';",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Postgres),
        category: "날짜",
        keyword: "NOW() / DATE_TRUNC / INTERVAL",
        signature: "DATE_TRUNC('day', created_at)  |  NOW() - INTERVAL '7 days'",
        desc_ko: "PostgreSQL 날짜 절삭 및 기간(INTERVAL) 연산입니다.",
        desc_en: "Truncate timestamps and perform interval arithmetic in PostgreSQL.",
        example: "SELECT DATE_TRUNC('day', created_at) AS day, COUNT(*)\nFROM logs\nWHERE created_at >= NOW() - INTERVAL '7 days'\nGROUP BY 1;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Postgres),
        category: "UPSERT",
        keyword: "INSERT ... ON CONFLICT DO UPDATE",
        signature: "INSERT INTO t (...) VALUES (...) ON CONFLICT (id) DO UPDATE SET ...",
        desc_ko: "PostgreSQL에서 키 충돌 시 자동 업데이트하는 UPSERT 구문입니다.",
        desc_en: "PostgreSQL UPSERT on primary/unique key conflict.",
        example: "INSERT INTO users (id, name)\nVALUES (1, 'Alice')\nON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name;",
    },

    // ── MySQL / MariaDB ──
    SqlHelpEntry {
        db: Some(DatabaseKind::Mysql),
        category: "NULL/조건",
        keyword: "IFNULL / IF",
        signature: "IFNULL(expr, default)  |  IF(cond, true_val, false_val)",
        desc_ko: "MySQL/MariaDB의 NULL 치환(IFNULL) 및 3항 조건 함수(IF)입니다.",
        desc_en: "MySQL NULL fallback (IFNULL) and inline conditional (IF).",
        example: "SELECT IFNULL(nickname, 'Guest'), IF(active = 1, 'Y', 'N')\nFROM users;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Mysql),
        category: "문자열 집계",
        keyword: "GROUP_CONCAT",
        signature: "GROUP_CONCAT(col ORDER BY col SEPARATOR ', ')",
        desc_ko: "MySQL/MariaDB에서 그룹 내 행들의 문자열을 하나로 합칩니다.",
        desc_en: "Concatenate grouped row values in MySQL/MariaDB.",
        example: "SELECT dept_id, GROUP_CONCAT(name ORDER BY name SEPARATOR ', ') AS members\nFROM employees\nGROUP BY dept_id;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Mysql),
        category: "날짜",
        keyword: "DATE_FORMAT / DATE_ADD / NOW()",
        signature: "DATE_FORMAT(NOW(), '%Y-%m-%d %H:%i:%s')  |  DATE_ADD(NOW(), INTERVAL 7 DAY)",
        desc_ko: "MySQL 날짜 포맷팅(%Y-%m-%d %H:%i:%s) 및 날짜 가감 함수입니다.",
        desc_en: "Format and add/subtract dates in MySQL.",
        example: "SELECT DATE_FORMAT(created_at, '%Y-%m-%d'), COUNT(*)\nFROM orders\nWHERE created_at >= DATE_SUB(NOW(), INTERVAL 7 DAY)\nGROUP BY 1;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Mysql),
        category: "UPSERT",
        keyword: "ON DUPLICATE KEY UPDATE",
        signature: "INSERT INTO t (id, name) VALUES (1, 'A') ON DUPLICATE KEY UPDATE name = VALUES(name)",
        desc_ko: "MySQL/MariaDB에서 중복 키 발생 시 UPDATE로 전환하는 UPSERT 문법입니다.",
        desc_en: "MySQL UPSERT when a primary or unique key already exists.",
        example: "INSERT INTO users (id, name)\nVALUES (1, 'Alice')\nON DUPLICATE KEY UPDATE name = VALUES(name);",
    },

    // ── SQLite ──
    SqlHelpEntry {
        db: Some(DatabaseKind::Sqlite),
        category: "날짜",
        keyword: "STRFTIME / DATETIME / DATE",
        signature: "STRFTIME('%Y-%m-%d %H:%M:%S', 'now', 'localtime')",
        desc_ko: "SQLite 내장 날짜 포맷 및 현재 시각('now', 'localtime') 조회 함수입니다.",
        desc_en: "SQLite date/time formatting and localtime calculation.",
        example: "SELECT STRFTIME('%Y-%m-%d', created_at) AS day, COUNT(*)\nFROM logs\nGROUP BY day;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Sqlite),
        category: "NULL/집계",
        keyword: "IFNULL / GROUP_CONCAT",
        signature: "IFNULL(col, 'N/A')  |  GROUP_CONCAT(col, ', ')",
        desc_ko: "SQLite NULL 치환 및 그룹 문자열 결합 함수입니다.",
        desc_en: "SQLite NULL replacement and group string concatenation.",
        example: "SELECT dept_id, GROUP_CONCAT(IFNULL(name, 'Unknown'), ', ')\nFROM employees\nGROUP BY dept_id;",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Sqlite),
        category: "메타데이터",
        keyword: "PRAGMA table_info / sqlite_master",
        signature: "PRAGMA table_info('users');  |  SELECT * FROM sqlite_master;",
        desc_ko: "SQLite 테이블 컬럼 정보 및 전체 객체(테이블/뷰/인덱스) 정의를 조회합니다.",
        desc_en: "Inspect SQLite table columns and schema objects.",
        example: "PRAGMA table_info('users');",
    },
    SqlHelpEntry {
        db: Some(DatabaseKind::Sqlite),
        category: "UPSERT",
        keyword: "INSERT ... ON CONFLICT",
        signature: "INSERT INTO t (id, name) VALUES (1, 'A') ON CONFLICT(id) DO UPDATE SET name = excluded.name",
        desc_ko: "SQLite 3.24+ UPSERT 구문입니다.",
        desc_en: "SQLite 3.24+ UPSERT syntax on key conflict.",
        example: "INSERT INTO users (id, name)\nVALUES (1, 'Alice')\nON CONFLICT(id) DO UPDATE SET name = excluded.name;",
    },
];
