# 1단계: 요구사항 및 환경 분석서

## 1. 배경 및 목적
GUI 환경에서는 DBeaver 같은 도구를 통해 손쉽게 데이터베이스에 접속하고 테이블 구조와 데이터를 확인할 수 있다. 그러나 운영 서버, 베스천 호스트, 컨테이너 등 터미널(SSH) 접속만 가능한 환경에서는 별도의 GUI 도구를 실행할 수 없다.
본 프로젝트(`RDBClient`)는 이러한 터미널 전용 환경에서도 초보자가 별도 CLI 명령어를 암기하지 않고, NCurses 계열의 직관적인 TUI(Terminal User Interface) 화면을 통해 DB 접속, 스키마/테이블 구조 탐색, SQL 쿼리 실행 및 결과 확인을 수행할 수 있는 도구를 만드는 것을 목표로 한다.

## 2. 타겟 환경 및 배포 요구사항
### 2.1 운영체제
- **1차 타겟**: Linux (`x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu`)
- **2차 타겟**: macOS (`aarch64-apple-darwin` / `x86_64-apple-darwin`)
- SSH 터미널 에뮬레이터(UTF-8, ANSI 256색 또는 TrueColor, 80x24 이상 화면 크기)에서 깨짐 없이 동작해야 한다.

### 2.2 배포 및 실행 편의성
- Python/Node 등 런타임 설치가 제한된 폐쇄망 또는 최소 설치 Linux 서버에서도 실행 파일 하나만 복사하면 동작할 수 있도록 **Rust 단일 바이너리** 형태로 빌드한다.
- 설정 및 연결 프로파일은 사용자 홈 디렉터리(`~/.config/rdbclient/connections.toml` 등 XDG 표준 경로)에 저장하며, 민감한 비밀번호 처리 방식을 명확히 제어한다.

## 3. 지원 데이터베이스 및 드라이버 분석
| DB 종류 | Rust 크레이트 후보 | 런타임 외부 의존성 | 비고 |
|---|---|---|---|
| **PostgreSQL** | `sqlx` (`postgres`, `tls-rustls`) | 없음 (순수 Rust) | SSL/TLS 연결 포함 정적 링크 가능 |
| **MySQL / MariaDB** | `sqlx` (`mysql`, `tls-rustls`) | 없음 (순수 Rust) | MySQL 5.7/8.0 및 MariaDB 호환 |
| **SQLite** | `sqlx` (`sqlite`) 또는 `rusqlite` (`bundled`) | 없음 (`bundled` 시 내장) | 로컬 파일 DB 즉시 열기 지원 |
| **Oracle** | `oracledb` (공식 순수 Rust Thin 드라이버) | 없음 (순수 Rust) | JDBC Thin처럼 Oracle Net(TNS/TTC) 프로토콜 직접 통신 |

### 3.1 Oracle 지원 시 고려사항
- 기존 `oracle` 크레이트(ODPI-C 기반)는 Oracle Instant Client(`libclntsh`) 설치가 필요하지만, Oracle 공식 순수 Rust 드라이버인 `oracledb` 크레이트(Thin 모드)를 사용하면 JDBC Thin 드라이버와 동일하게 **Oracle Client 설치 없이 TCP로 직접 Oracle Net(TNS/TTC) 통신**이 가능하다.
- 따라서 Linux와 macOS 모두에서 별도의 클라이언트 라이브러리 설치나 `LD_LIBRARY_PATH` 설정 없이 단일 실행 파일만으로 4종 DB(PostgreSQL, MySQL/MariaDB, SQLite, Oracle)에 모두 접속할 수 있다.

## 4. 사용자 페르소나 및 핵심 시나리오
### 4.1 타겟 사용자
- `psql`, `mysql`, `sqlplus` 등 DB별 CLI 명령어와 메타 명령(`\dt`, `SHOW TABLES`, `DESC` 등)에 익숙하지 않은 개발자 및 운영자.
- DBeaver의 좌측 트리 + 상단 SQL 편집기 + 하단 결과 그리드 구성을 선호하는 사용자.

### 4.2 핵심 유즈케이스
1. **연결 관리**: 새 DB 연결(종류, 호스트, 포트, DB명/서비스명, 사용자, 비밀번호)을 생성·수정·삭제하고 연결 테스트를 수행한다.
2. **스모크 탐색 (DB/스키마/테이블 트리)**: 접속 후 좌측 트리에서 스키마(또는 데이터베이스)와 테이블/뷰 목록을 화살표 키로 탐색한다.
3. **테이블 구조 확인**: 테이블을 선택하면 즉시 컬럼명, 데이터 타입, NULL 허용 여부, 기본키(PK), 기본값, 인덱스 정보를 표 형태로 확인한다.
4. **샘플 데이터 미리보기**: SQL을 직접 쓰지 않아도 단축키 하나로 선택한 테이블의 상위 100건(`SELECT * ... LIMIT 100` / `FETCH FIRST 100 ROWS ONLY`)을 바로 조회한다.
5. **SQL 쿼리 실행**: 쿼리 에디터에서 SQL을 입력·실행(`Ctrl+Enter` 또는 `F5`)하고, 실행 시간·영향 받은 행 수·결과 테이블을 확인한다.
6. **결과 탐색 및 내보내기**: 결과가 넓거나 행이 많을 때 상하/좌우 스크롤 및 페이지 이동을 지원하고, 필요 시 CSV/JSON으로 저장한다.
7. **초보자 가이드**: 화면 하단에 현재 포커스 기준 핵심 단축키를 항상 표시하고, `?` 또는 `F1` 키로 전체 단축키 및 사용법 팝업을 띄운다.

## 5. 비기능 요구사항
- **반응성**: DB 접속 및 쿼리 실행은 비동기(`tokio`)로 처리하여, 긴 쿼리 실행 중에도 TUI 화면이 멈추지 않고 로딩 인디케이터와 취소 안내를 표시한다.
- **터미널 호환성**: 마우스 지원(클릭으로 포커스 이동/행 선택)을 제공하되, 마우스가 안 되는 SSH 환경에서도 **100% 키보드만으로 모든 기능**을 조작할 수 있어야 한다.
- **안전성**: 연결 종료 시 터미널 Raw Mode 및 Alternate Screen을 반드시 복구(panic hook 포함)하여 터미널이 깨지지 않게 한다.
- **보안**: 프로파일 저장 시 비밀번호 저장 여부를 선택하게 하고, 파일 권한을 소유자 전용(`0600`)으로 설정한다.
