# RDBClient

[English](README.md) | [한국어](README.ko.md)

초보자부터 실무 개발자까지 터미널에서 바로 사용할 수 있는 크로스 플랫폼 멀티 RDB TUI 클라이언트입니다.

![RDBClient Demo](docs/demo.svg)

> **단독 실행 바이너리**: RDBClient는 별도의 DB 클라이언트 라이브러리나 런타임 없이 단일 실행 파일(`rdbclient` / `rdbclient.exe`)로 바로 실행됩니다(SSH 터널링 사용 시에만 시스템 `ssh` 클라이언트를 호출합니다).
> **기본 언어 안내**: 프로그램 최초 실행 시 기본 UI 언어는 **영어(English)**입니다. **환경설정**(`Alt+U` / `F10`, 연결 화면에서는 `s`) → `Language` 항목에서 언제든 **한국어**로 변경할 수 있습니다.

## 지원 데이터베이스
- **PostgreSQL** (`sqlx`)
- **MySQL / MariaDB** (`sqlx`)
- **SQLite** (파일 선택 다이얼로그 지원)
- **Oracle Database** (`oracledb` Thin 모드 — 별도 Oracle Client 설치 불필요)

## 주요 기능
- **멀티 탭 SQL 에디터**: VIM 모드 / 일반 TEXT 모드 전환(`F3` / `Alt+G`), 세션 자동 저장, SQL 포맷팅(`Alt+F`), 모든 스크롤 영역 오른쪽 테두리 스크롤바 표시
- **VIM 모드 고급 지원**:
  - 모션·연산자·비주얼 선택(`v`/`V`)·텍스트 오브젝트(`dt;`, `ct;`, `diw`, `ciw`, `u`)
  - `/` 검색(`n`/`N`), 커서 아래 단어 검색(`*`/`#`), `:set ic`/`:set noic`(`ignorecase`), `:set hls`/`:set nohls`(`hlsearch`), `:noh` 지원
  - 명령라인(`:`): `:w`, `:w <경로>`, `:wq`, `:e`, `:e <경로>`, `:q`, `:q!`, `:tabnew`, `:bd`, `:fmt`, `:<줄번호>`
- **실시간 컨텍스트 기반 SQL 자동완성**: 타이핑 중 자동 추천 및 `Ctrl+Space` 수동 호출 지원(키워드, 스키마, 쉼표 구분 `FROM a, b` 다중 별칭 포함 테이블·컬럼 추천, 기본 `Tab` 수락 및 설정에서 `Enter` 수락 전환 가능)
- **트랜잭션 & 안전장치**: 연결별 `Read-Only` 모드, `Auto-Commit ON/OFF`(`Alt+A`), `COMMIT`(`Alt+M`), `ROLLBACK`(`Alt+Z`), 파괴적 SQL 확인 창, `PROD`/`STG`/`DEV` 환경 배지
- **실행 제어 & 분석**: 실행 중 작업 취소(`Esc` / `Ctrl+C`), 원클릭 실행 계획 조회 `EXPLAIN`(`Alt+I`), 자동 페이징
- **탐색기 & 구조/DDL**: 실시간 테이블 필터(`/`), 테이블 구조·인덱스 조회, 테이블 DDL 내보내기(`x`/`d`), `INSERT`/`UPDATE` 템플릿 생성(`i`/`u`)
- **결과 그리드**: 결과 내 검색(`/` · `n`/`N`), 컬럼 정렬(`s`), 행 상세 보기 및 JSON 포맷(`Enter`), 행/단일 셀 복사(`y`/`Y`/`Alt+C`/드래그), CSV·JSON 내보내기(`x`, 경로 선택 다이얼로그 지원)
- **Antigravity / SSH 터미널 호환**: `OSC 52` + `tmux` 패스스루 + 로컬 OS 클립보드(`pbcopy` / `wl-copy` / `xclip` / `clip`) 및 `F12` 터미널 마우스 선택 모드 전환
- **SSH 터널링**: 연결 프로필별 `ssh -N -L` 로컬 포트 포워딩 지원
- **자동 업데이트 & 롤백**: TUI 실행 시 백그라운드에서 GitHub Releases 최신 버전을 확인하고, `y` 선택 시 SHA-256 검증 후 바이너리를 교체하고 즉시 재시작합니다(`rdbclient update`, `--check`, `--list`, `<VERSION>`, `--force` 지원).
- **다국어 & 키맵 프리셋**: 한국어/영어 UI, `Antigravity Remote`, `macOS`, `Linux`, `Windows`, 사용자 지정 단축키 지원

## 설치 및 제거

### macOS / Linux
```bash
# GitHub Releases 프리빌드 바이너리 원라인 설치 (Rust 설치 불필요)
curl -fsSL https://raw.githubusercontent.com/seraph92/RDBClient/main/install.sh | bash

# 또는 저장소 클론 후 로컬 빌드 설치 (/usr/local/bin 또는 ~/.local/bin 자동 선택)
./install.sh

# 설치 경로 직접 지정 / 시스템 전역 설치
./install.sh /opt/bin
./install.sh --system
```

자체 업데이트 및 특정 버전 롤백:
```bash
rdbclient update            # 최신 릴리즈로 업데이트
rdbclient update --check    # 업데이트 가능 여부만 확인
rdbclient update --list     # 게시된 릴리즈 목록 확인
rdbclient update v0.2.1     # 특정 과거/지정 버전으로 교체·롤백
rdbclient update --force    # 동일 버전이어도 강제 재설치
```

제거:
```bash
./scripts/uninstall.sh          # 바이너리만 제거 (설정 보존)
./scripts/uninstall.sh --purge  # 설정·히스토리까지 모두 제거
```

### Windows (PowerShell)
```powershell
# GitHub Releases 프리빌드 바이너리 원라인 설치 (%LOCALAPPDATA%\Programs\RDBClient)
irm https://raw.githubusercontent.com/seraph92/RDBClient/main/scripts/install.ps1 | iex

# 또는 저장소 클론 후 로컬 빌드/릴리즈 설치
.\scripts\install.ps1
.\scripts\install.ps1 -FromRelease
```

제거:
```powershell
.\scripts\uninstall.ps1         # 바이너리 및 PATH 제거 (설정 보존)
.\scripts\uninstall.ps1 -Purge  # 설정까지 모두 제거
```

## 기본 단축키 (`Antigravity Remote` 기본 프리셋)
| 구분 | 단축키 | 기능 |
|---|---|---|
| 공통 | `Alt+1` / `Alt+2` / `Alt+3` | 탐색기 / 에디터 / 결과 패널 이동 |
| 공통 | `Alt+U` (`F10`) | 환경설정 및 단축키 설정 |
| 공통 | `Alt+K` (`F1`, `?`) | 단축키 도움말 |
| 공통 | `Alt+H` | DB별 SQL 문법 도움말 |
| 공통 | `F12` | 터미널 마우스 선택 모드 전환 (원본 복사) |
| 에디터 | `Alt+R` (`F5`) / `Alt+Enter` (`F6`) | 전체 SQL 실행 / 현재 줄 실행 |
| 에디터 | `Ctrl+Space` | SQL 자동완성 |
| 에디터 | `Alt+I` | 실행 계획 (`EXPLAIN`) |
| 에디터 | `Alt+A` / `Alt+M` / `Alt+Z` | Auto-Commit 전환 / COMMIT / ROLLBACK |
| 탐색기 | `/` / `p` / `i` / `u` | 테이블 필터 / 미리보기 / INSERT·UPDATE 템플릿 |
| 결과 | `/` / `s` / `Enter` / `y` / `Y` / `x` | 결과 검색 / 정렬 / 행 상세 / 행·셀 복사 / 내보내기 |

> 환경설정(`Alt+U` 또는 `F10`)에서 `macOS`, `Linux`, `Windows` 프리셋으로 전환하거나 모든 단축키를 개별 지정할 수 있습니다.

## 추가 문서
- [아키텍처 및 설계 문서 목록](docs/README.md)
- [보안 정책](SECURITY.md)

## CLI 배치 모드 (표준 출력 내보내기)
저장된 연결 프로파일을 이용해 TUI를 띄우지 않고 쿼리를 실행한 뒤 결과를 `stdout`으로 바로 출력할 수 있습니다:

```bash
# 저장된 연결 목록 확인
rdbclient --list-connections

# 쿼리 실행 후 표(기본값), CSV, JSON, TSV 형식으로 표준 출력
rdbclient -c prod-analytics -q "SELECT id, name FROM users LIMIT 10"
rdbclient -c prod-analytics -q "SELECT id, name FROM users" --format csv > users.csv
rdbclient -c prod-analytics -f report.sql --format json
echo "SELECT COUNT(*) AS cnt FROM orders;" | rdbclient -c prod-analytics --format tsv

# 설치하지 않고 Cargo로 바로 실행할 때는 `--` 뒤에 인자를 전달
cargo run --release -- -c prod-analytics -q "SELECT id, name FROM users" --format tsv
```

### 셸 스크립트에서 `tsv` 출력 활용하기
```bash
# `--no-header`(`-N`)로 헤더 행을 생략한 뒤 탭(\t) 구분으로 컬럼을 읽어 처리
rdbclient -c prod-analytics -q "SELECT id, name FROM users" --format tsv --no-header \
  | while IFS=$'\t' read -r id name; do
      echo "User #$id: $name"
    done
```

## 개발 및 테스트
```bash
cargo test
cargo build --release
```

## 라이선스
[MIT License](LICENSE)를 따릅니다. 포함된 서드파티 크레이트 라이선스 고지는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)를 참고하세요.
