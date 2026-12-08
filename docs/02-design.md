# 2단계: 아키텍처 및 TUI 상세 설계서

## 1. 전체 아키텍처
UI 렌더링과 DB I/O를 분리하여, 쿼리 실행 중에도 화면이 멈추지 않는 비동기 이벤트 기반 구조를 채택한다.

```
┌──────────────────────────────────────────────────────────┐
│                 TUI Layer (ratatui + crossterm)          │
│  - Connection Manager / Main 3-Pane / Help / Export Modal │
└───────────────────────────┬──────────────────────────────┘
                            │ AppAction / UiEvent (mpsc)
┌───────────────────────────▼──────────────────────────────┐
│               App State & Event Loop (tokio)             │
│  - 포커스 관리, 탭 상태, 히스토리, 페이징/스크롤 상태     │
└───────────────────────────┬──────────────────────────────┘
                            │ Async Command / Result Channel
┌───────────────────────────▼──────────────────────────────┐
│                  DB Service & Driver Layer               │
│  - DbDriver Trait (async)                                │
│  ├── PostgresDriver (sqlx::PgPool)                       │
│  ├── MysqlDriver    (sqlx::MySqlPool)                    │
│  ├── SqliteDriver   (sqlx::SqlitePool)                   │
│  └── OracleDriver   (oracledb::Connection via spawn_blocking)│
└──────────────────────────────────────────────────────────┘
                            │
┌───────────────────────────▼──────────────────────────────┐
│              Config Store (~/.config/rdbclient/)         │
│  - connections.toml (권한 0600), settings.toml,          │
│    query_history.txt                                     │
└──────────────────────────────────────────────────────────┘
```

## 2. 디렉터리 및 모듈 구조
```text
RDBClient/
├── Cargo.toml
├── docs/
│   ├── 01-analysis.md
│   ├── 02-design.md
│   ├── 03-test-plan.md
│   └── 04-test-report.md
└── src/
    ├── main.rs              # 진입점, 터미널 초기화/복구(panic hook), 메인 이벤트 루프
    ├── app.rs               # 애플리케이션 전역 상태(AppState), 액션 처리, 비동기 메시지 수신
    ├── config.rs            # 연결 프로파일 및 쿼리 히스토리 저장/로드
    ├── db/
    │   ├── mod.rs           # DbDriver 트레이트, 공통 데이터 모델, 팩토리 함수
    │   ├── postgres.rs      # PostgreSQL 드라이버 구현
    │   ├── mysql.rs         # MySQL/MariaDB 드라이버 구현
    │   ├── sqlite.rs        # SQLite 드라이버 구현
    │   └── oracle.rs        # Oracle 드라이버 구현 (feature = "oracle")
    └── ui/
        ├── mod.rs           # 공통 레이아웃, 테마 색상, 하단 단축키 바
        ├── connection.rs    # 연결 목록/생성/수정/테스트 화면
        ├── explorer.rs      # 좌측 DB/스키마/테이블 트리 뷰
        ├── editor.rs        # SQL 쿼리 에디터 및 테이블 구조(컬럼/인덱스) 탭
        ├── results.rs       # 쿼리 결과 테이블 그리드(상하/좌우 스크롤)
        └── modals.rs        # 도움말(?/F1), 내보내기(CSV/JSON), 에러/확인 팝업
```

## 3. DB 추상화 및 데이터 모델 설계
### 3.1 핵심 모델
- `DatabaseKind`: `Postgres`, `Mysql`, `Sqlite`, `Oracle`
- `ConnectionProfile`: `id`, `name`, `kind`, `host`, `port`, `database` (Oracle은 Service Name/SID), `username`, `password` (선택 저장), `ssl_mode`
- `TableSummary`: `schema`, `name`, `table_type` (`TABLE`, `VIEW`)
- `ColumnInfo`: `name`, `data_type`, `nullable`, `is_pk`, `default_value`, `comment`
- `IndexInfo`: `name`, `columns`, `is_unique`, `is_primary`
- `QueryResult`: `columns: Vec<String>`, `rows: Vec<Vec<String>>`, `affected_rows: u64`, `elapsed_ms: u128`, `is_select: bool`

### 3.2 `DbDriver` 트레이트
```rust
#[async_trait]
pub trait DbDriver: Send + Sync {
    async fn ping(&self) -> anyhow::Result<()>;
    async fn list_schemas(&self) -> anyhow::Result<Vec<String>>;
    async fn list_tables(&self, schema: &str) -> anyhow::Result<Vec<TableSummary>>;
    async fn describe_table(&self, schema: &str, table: &str) -> anyhow::Result<TableDetail>;
    async fn execute_query(&self, sql: &str) -> anyhow::Result<QueryResult>;
    async fn preview_table(&self, schema: &str, table: &str, limit: usize) -> anyhow::Result<QueryResult>;
}
```
- `OracleDriver`는 순수 Rust Thin 모드 드라이버(`oracledb` 크레이트)를 사용하여 별도의 Oracle Client 없이 TNS/TTC 프로토콜로 직접 통신하며, 동기 API를 `tokio::task::spawn_blocking` 내부에서 실행해 비동기 이벤트 루프를 블로킹하지 않는다.

### 3.3 DB별 메타데이터 조회 전략
| 항목 | PostgreSQL | MySQL / MariaDB | SQLite | Oracle |
|---|---|---|---|---|
| 스키마 목록 | `information_schema.schemata` | `SHOW DATABASES` | `"main"` (고정) | `ALL_USERS` 또는 현재 사용자 |
| 테이블 목록 | `information_schema.tables` | `information_schema.tables` | `sqlite_master` | `ALL_TABLES` / `ALL_VIEWS` |
| 컬럼/PK 정보 | `information_schema.columns` + `table_constraints` | `information_schema.columns` (`COLUMN_KEY`) | `PRAGMA table_info(table)` | `ALL_TAB_COLUMNS` + `ALL_CONSTRAINTS` |
| 인덱스 정보 | `pg_indexes` | `SHOW INDEX FROM ...` | `PRAGMA index_list` / `index_info` | `ALL_INDEXES` / `ALL_IND_COLUMNS` |
| 100건 미리보기 | `LIMIT 100` | `LIMIT 100` | `LIMIT 100` | `FETCH FIRST 100 ROWS ONLY` |

## 4. 초보자 친화적 TUI 화면 설계
### 4.1 시작 화면 (연결 관리자)
프로그램 실행 시 저장된 연결 목록을 즉시 보여주며, 초보자도 한눈에 새 연결을 추가하거나 바로 접속할 수 있다.
```text
┌─────────────────────────── RDBClient - 연결 관리 ───────────────────────────┐
│ 저장된 연결 프로파일                 │ 선택된 연결 상세                      │
│ > [PG] local-dev-postgres            │ 이름: local-dev-postgres              │
│   [MY] staging-mariadb               │ 종류: PostgreSQL                    │
│   [SQ] sample.db                     │ 호스트: 127.0.0.1:5432              │
│   [OR] legacy-oracle                 │ DB: app_db / 사용자: postgres       │
│                                      │ 상태: [Enter] 접속  [t] 연결 테스트   │
├──────────────────────────────────────┴──────────────────────────────────────┤
│ [Enter] 접속  [n] 새 연결  [e] 수정  [d] 삭제  [t] 연결 테스트  [q] 종료    │
└─────────────────────────────────────────────────────────────────────────────┘
```

### 4.2 메인 작업 화면 (DBeaver 스타일 3분할 레이아웃)
접속 완료 후 좌측 탐색기, 우측 상단(쿼리 에디터 / 테이블 구조 탭), 우측 하단(실행 결과)으로 구성한다. 현재 포커스된 패널은 **강조 테두리 색상(Cyan/Yellow)**으로 명확히 구분한다.

```text
┌─ RDBClient [PG: local-dev-postgres | public.users] ────────── [?]도움말 ────┐
│┌─ 탐색기 (1) ──────┐┌─ [Tab1: SQL 에디터]  Tab2: 테이블 구조 (2) ───────────┐│
││ ▼ public          ││ 1 | SELECT id, email, created_at                      ││
││   ▸ orders        ││ 2 | FROM public.users                                 ││
││   ▾ users         ││ 3 | ORDER BY id DESC LIMIT 50;                        ││
││   ▸ sessions      ││                                                       ││
││ ▸ analytics       ││ [F5 / Ctrl+R] 실행  [Ctrl+L] 지우기  [Ctrl+H] 히스토리││
││                   │├───────────────────────────────────────────────────────┤│
││                   ││ 실행 결과 (3) - 50건 조회됨 (12ms)                    ││
││                   ││ id  │ email              │ created_at                 ││
││                   ││ 102 │ alice@example.com  │ 2026-11-23 09:10:00        ││
││                   ││ 101 │ bob@example.com    │ 2026-11-23 08:42:11        ││
││                   ││ ◄── 좌우 스크롤: ←/→   행 이동: ↑/↓  [x] CSV 저장 ──► ││
│└───────────────────┘└───────────────────────────────────────────────────────┘│
│ [Tab] 패널 이동  [1/2/3] 바로 이동  [p] 100건 미리보기  [c] 연결목록  [q] 종료│
└─────────────────────────────────────────────────────────────────────────────┘
```

### 4.3 테이블 구조 탭 (`Tab2: 테이블 구조`)
탐색기에서 테이블을 선택하고 `Enter` 또는 `s`를 누르면 SQL을 입력하지 않아도 컬럼과 인덱스 정보가 표로 표시된다.
- **상단 섹션 (컬럼 목록)**: `PK`, `컬럼명`, `데이터 타입`, `NULL`, `기본값`
- **하단 섹션 (인덱스 목록)**: `인덱스명`, `유니크 여부`, `대상 컬럼`

### 4.4 SQL 에디터 입력 모드 (`VIM` / `TEXT`)
- **일반 TEXT 모드**: 별도 모드 전환 없이 즉시 타이핑, 방향키, Backspace/Delete, Home/End로 편집한다.
- **VIM 모드**: `NORMAL` / `INSERT` 서브모드를 지원한다.
  - 이동(`h/j/k/l`, `w/e/b`, `0/^/$`, `gg/G`, `f/F/t/T<문자>`, `;`/`,`), 입력 전환(`i/a/I/A/o/O`, `Esc`), 편집(`x`, `r<문자>`, `s/S`, `D/C`, `dd/cc/yy`, `p`, `u`), 연산자+모션 조합(`dt;`, `ct;`, `df;`, `cf;`, `dw`, `cw`, `yw`, `diw`, `ciw`, `di"`, `ci"`) 등 핵심 Vim 키를 지원한다.
  - 에디터 제목 표시줄에 `[VIM: NORMAL]` 또는 `[VIM: INSERT]` 배지를 표시해 현재 상태를 즉시 파악할 수 있다.
- **쿼리 저장 및 불러오기**: `Ctrl+S`로 현재 쿼리에 이름을 붙여 `~/.config/rdbclient/saved_queries.toml`에 저장하고, `Ctrl+O`로 저장된 쿼리 목록을 열어 에디터로 불러오거나 삭제할 수 있다.
- **모드 전환 및 영구 저장**: `F3` 키로 `VIM` 모드와 `TEXT` 모드를 즉시 전환하며, 변경 즉시 `~/.config/rdbclient/settings.toml`에 저장되어 재실행 시에도 유지된다.

### 4.5 SSH 터미널 호환 단축키 설계
SSH 환경에서는 `Ctrl+Enter` 등 일부 조합 키가 터미널에 의해 가로채어지거나 `Enter`와 구분되지 않는 경우가 많다. 이를 방지하기 위해 모든 주요 동작에 **표준 SSH 안전 키**를 함께 매핑한다.
- **패널 전환**: `Tab` / `Shift+Tab`, 또는 `Alt+1` / `Alt+2` / `Alt+3` (에디터 입력 중이 아닐 때는 `1`/`2`/`3`도 동작)
- **전체 쿼리 실행**: `Ctrl+R` (또는 `F5`)
- **현재 라인 쿼리 실행**: `Opt+Enter` (`Alt+Enter`) / `Ctrl+J` (또는 `Ctrl+Enter` / `F6`)
- **에디터 입력 모드 전환 (`VIM` ↔ `TEXT`)**: `Ctrl+G` (또는 `F3`, 선택한 모드는 `settings.toml`에 자동 저장)
- **에디터 ↔ 테이블 구조 탭 전환**: `Ctrl+T` (또는 `F2`)
- **멀티 SQL 탭 관리**: `Ctrl+N` (새 탭), `Ctrl+P` / `Ctrl+E` (이전·다음 탭), `Ctrl+W` (탭 닫기)
- **선택 테이블 100건 미리보기**: 탐색기에서 `p` (또는 `F4`)
- **도움말 팝업**: `Ctrl+K` (또는 `F1`, 비입력 시 `?`)
- **결과 내보내기**: 결과 포커스 시 `x` (CSV/JSON 선택 저장)
- **연결 관리자로 복귀**: `Ctrl+X` (또는 `F9`, 비입력 시 `c`)

## 5. 에러 처리 및 초보자 안내 전략
- **연결 실패**: 호스트/포트 연결 불가, 인증 실패, 타임아웃, 서비스명/SID 오류를 구분하여 원인과 확인 포인트를 한국어로 안내한다.
- **파괴적 쿼리 방지**: `DROP`, `TRUNCATE`, `DELETE`(WHERE 절 없음) 실행 시 실행 전 확인 모달을 한 번 띄워 초보자의 실수를 방지한다.
