# 3단계: 테스트 계획서

## 1. 테스트 목표
`RDBClient`의 핵심 기능(설정/비밀번호 보안 저장, VIM/TEXT 에디터 모드 전환 및 저장, SQLite 기반 DB 드라이버 동작, 파괴적 쿼리 방지, TUI 렌더링 안정성)이 의도한 대로 동작하는지 자동화된 테스트로 검증한다.

## 2. 테스트 범위 및 항목
| 구분 | 테스트 대상 | 검증 내용 |
|---|---|---|
| **설정 저장소** | `ConfigStore` | 연결 프로파일 CRUD, `save_password=false` 시 비밀번호 마스킹, `0600` 파일 권한, `VIM`/`TEXT` 에디터 모드 영구 저장, 쿼리 히스토리 |
| **SQL 에디터** | `SqlEditorState` | `TEXT` 모드 편집/이동/Undo, `VIM` 모드(`Normal`/`Insert`, `i/a/o/O/Esc`, `h/j/k/l`, `w/b`, `0/$`, `gg/G`, `x/dd/yy/p/u`) |
| **DB 드라이버** | `SqliteDriver` | 실제 SQLite DB 파일 접속, `ping`, 스키마/테이블/뷰 목록 조회, 테이블 구조(컬럼·PK·인덱스) 조회, `preview_table`, `SELECT`/`DML` 실행 |
| **쿼리 안전성** | `db::mod` | `is_select_like_query`, `is_destructive_query`(`DROP`, `TRUNCATE`, `WHERE` 없는 `DELETE` 감지) |
| **TUI 렌더링** | `ui::draw` + `TestBackend` | 연결 관리자, 3분할 워크스페이스, 도움말 모달, 연결 생성 폼 모달 렌더링 시 패닉 없음 확인 |
| **빌드 검증** | `cargo build --release` | 릴리즈 바이너리 정상 빌드 여부 확인 |

## 3. 비고 (외부 DB 서버 의존성)
- PostgreSQL, MySQL/MariaDB, Oracle 드라이버는 컴파일 및 타입 체크(`cargo check`)로 API 정합성을 검증하며, 실제 원격 DB 서버가 없는 로컬 테스트 환경에서는 `SqliteDriver`를 통해 `DbDriver` 트레이트 계약을 통합 테스트한다.
