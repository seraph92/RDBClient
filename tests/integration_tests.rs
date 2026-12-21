// RDBClient의 설정 저장, VIM/TEXT 에디터, SQLite DB 드라이버, TUI 렌더링을 검증하는 통합 테스트

use crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use rdbclient::app::{App, FocusPane, ModalState, Screen};
use rdbclient::config::{
    AppSettings, ConfigStore, ConnectionProfile, DatabaseKind, EditorMode, Language,
};
use rdbclient::db::{build_paged_query, connect_driver, is_destructive_query, is_select_like_query};
use rdbclient::editor_state::{SqlEditorState, VimSubMode};
use rdbclient::ui;
use sqlx::sqlite::SqlitePoolOptions;
use tempfile::TempDir;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn test_config_store_profiles_permissions_and_editor_mode() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();

    let mut p1 = ConnectionProfile::new_template(DatabaseKind::Postgres);
    p1.name = "dev-pg".to_string();
    p1.password = "secret123".to_string();
    p1.save_password = true;

    let mut p2 = ConnectionProfile::new_template(DatabaseKind::Oracle);
    p2.name = "prod-ora".to_string();
    p2.password = "dont-save".to_string();
    p2.save_password = false;

    store.save_connections(&[p1, p2]).unwrap();
    let loaded = store.load_connections().unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].password, "secret123");
    assert_eq!(loaded[1].password, "");

    // 디스크의 connections.toml에는 평문 비밀번호 대신 enc:v1: 암호문이 저장되어야 함
    let raw_toml = std::fs::read_to_string(tmp.path().join("connections.toml")).unwrap();
    assert!(!raw_toml.contains("secret123"));
    assert!(raw_toml.contains("enc:v1:"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(tmp.path().join("connections.toml")).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }

    let settings = AppSettings {
        language: Language::En,
        editor_mode: EditorMode::Vim,
        preview_limit: 50,
        ..Default::default()
    };
    store.save_settings(&settings).unwrap();
    let loaded_settings = store.load_settings().unwrap();
    assert_eq!(loaded_settings.language, Language::En);
    assert_eq!(loaded_settings.editor_mode, EditorMode::Vim);
    assert_eq!(loaded_settings.preview_limit, 50);

    let h1 = store.append_history("SELECT 1;", 10).unwrap();
    let h2 = store.append_history("SELECT 2;", 10).unwrap();
    let h3 = store.append_history("SELECT 1;", 10).unwrap();
    assert_eq!(h1, vec!["SELECT 1;"]);
    assert_eq!(h2, vec!["SELECT 2;", "SELECT 1;"]);
    assert_eq!(h3, vec!["SELECT 1;", "SELECT 2;"]);
}

#[test]
fn test_editor_text_mode_and_vim_mode() {
    // 1. TEXT 모드 테스트
    let mut ed = SqlEditorState::new(EditorMode::Text);
    for ch in "SELECT 1".chars() {
        ed.handle_key(key(KeyCode::Char(ch)));
    }
    ed.handle_key(key(KeyCode::Enter));
    for ch in "FROM dual;".chars() {
        ed.handle_key(key(KeyCode::Char(ch)));
    }
    assert_eq!(ed.text(), "SELECT 1\nFROM dual;");
    assert_eq!(ed.mode_badge(), "[TEXT]");

    // 2. VIM 모드 전환 및 편집 테스트
    ed.set_mode(EditorMode::Vim);
    assert_eq!(ed.vim_submode, VimSubMode::Normal);
    assert_eq!(ed.mode_badge(), "[VIM: NORMAL]");

    // gg로 첫 줄 이동 후 dd로 첫 줄 삭제
    ed.handle_key(key(KeyCode::Char('g')));
    ed.handle_key(key(KeyCode::Char('g')));
    ed.handle_key(key(KeyCode::Char('d')));
    ed.handle_key(key(KeyCode::Char('d')));
    assert_eq!(ed.text(), "FROM dual;");

    // u로 실행 취소
    ed.handle_key(key(KeyCode::Char('u')));
    assert_eq!(ed.text(), "SELECT 1\nFROM dual;");

    // i로 Insert 모드 진입 후 텍스트 삽입, Esc로 Normal 복귀
    ed.handle_key(key(KeyCode::Char('i')));
    assert_eq!(ed.vim_submode, VimSubMode::Insert);
    ed.handle_key(key(KeyCode::Char('-')));
    ed.handle_key(key(KeyCode::Esc));
    assert_eq!(ed.vim_submode, VimSubMode::Normal);
}

#[test]
fn test_vim_operator_motions_dt_ct_diw_and_find() {
    let mut ed = SqlEditorState::new(EditorMode::Vim);
    ed.set_text("SELECT id, name FROM users;");

    // 'f'로 'i' 위치로 이동 후 dt; 로 ';' 직전까지 삭제
    ed.handle_key(key(KeyCode::Char('f')));
    ed.handle_key(key(KeyCode::Char('i')));
    assert_eq!(ed.cursor_col, 7);

    ed.handle_key(key(KeyCode::Char('d')));
    ed.handle_key(key(KeyCode::Char('t')));
    ed.handle_key(key(KeyCode::Char(';')));
    assert_eq!(ed.text(), "SELECT ;");

    // u로 복구 후 ct; 로 ';' 직전까지 변경 + Insert 모드 진입
    ed.handle_key(key(KeyCode::Char('u')));
    assert_eq!(ed.text(), "SELECT id, name FROM users;");

    ed.handle_key(key(KeyCode::Char('0')));
    ed.handle_key(key(KeyCode::Char('w')));
    ed.handle_key(key(KeyCode::Char('c')));
    ed.handle_key(key(KeyCode::Char('t')));
    ed.handle_key(key(KeyCode::Char(';')));
    assert_eq!(ed.vim_submode, VimSubMode::Insert);
    for ch in "* FROM orders".chars() {
        ed.handle_key(key(KeyCode::Char(ch)));
    }
    ed.handle_key(key(KeyCode::Esc));
    assert_eq!(ed.text(), "SELECT * FROM orders;");

    // ci" 테스트 ("alice" 안으로 이동 후 ci")
    ed.set_text("WHERE name = \"alice\"");
    ed.handle_key(key(KeyCode::Char('f')));
    ed.handle_key(key(KeyCode::Char('"')));
    ed.handle_key(key(KeyCode::Char('l')));
    ed.handle_key(key(KeyCode::Char('c')));
    ed.handle_key(key(KeyCode::Char('i')));
    ed.handle_key(key(KeyCode::Char('"')));
    assert_eq!(ed.vim_submode, VimSubMode::Insert);
    for ch in "bob".chars() {
        ed.handle_key(key(KeyCode::Char(ch)));
    }
    ed.handle_key(key(KeyCode::Esc));
    assert_eq!(ed.text(), "WHERE name = \"bob\"");
}

#[test]
fn test_saved_queries_save_load_and_delete() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;

    app.editor_mut()
        .set_text("SELECT * FROM users WHERE active = 1;");

    // Alt+S 로 저장 모달 열고 이름 입력 후 Enter
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT));
    assert!(matches!(app.modal, ModalState::SaveQuery { .. }));
    for ch in "활성 사용자 조회".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(app.modal, ModalState::None));
    assert_eq!(app.saved_queries.len(), 1);
    assert_eq!(app.saved_queries[0].name, "활성 사용자 조회");

    // 에디터 비운 뒤 새 App 인스턴스에서 Alt+O로 불러오기
    let mut app2 = App::new(store);
    app2.screen = Screen::Workspace;
    app2.focus = FocusPane::MainPanel;
    assert_eq!(app2.saved_queries.len(), 1);

    app2.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT));
    assert!(matches!(app2.modal, ModalState::SavedQueries { .. }));
    app2.handle_key(key(KeyCode::Enter));
    assert_eq!(app2.editor().text(), "SELECT * FROM users WHERE active = 1;");

    // Alt+O에서 d 키로 삭제 후 Esc로 닫기
    app2.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT));
    app2.handle_key(key(KeyCode::Char('d')));
    assert!(app2.saved_queries.is_empty());
    app2.handle_key(key(KeyCode::Esc));

    // Alt+S -> Tab 전환으로 실제 .sql 파일 저장 검증
    let out_sql_path = tmp.path().join("exports").join("active_users.sql");
    app2.editor_mut().set_text("SELECT id, email FROM users;");
    app2.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT));
    app2.handle_key(key(KeyCode::Tab));
    if let ModalState::SaveQuery { ref mut path, .. } = app2.modal {
        *path = out_sql_path.to_string_lossy().to_string();
    } else {
        panic!("Expected SaveQuery modal");
    }
    app2.handle_key(key(KeyCode::Enter));
    assert_eq!(
        std::fs::read_to_string(&out_sql_path).unwrap(),
        "SELECT id, email FROM users;"
    );
}

#[test]
fn test_app_f3_toggles_and_persists_editor_mode() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    assert_eq!(app.settings.editor_mode, EditorMode::Text);

    app.handle_key(key(KeyCode::F(3)));
    assert_eq!(app.settings.editor_mode, EditorMode::Vim);
    assert_eq!(app.editor().mode, EditorMode::Vim);

    // 새 App 인스턴스에서도 저장된 VIM 모드가 유지되는지 확인
    let app2 = App::new(store);
    assert_eq!(app2.settings.editor_mode, EditorMode::Vim);
    assert_eq!(app2.editor().mode, EditorMode::Vim);
}

#[test]
fn test_query_classifiers() {
    assert!(is_select_like_query("  -- comment\nSELECT * FROM users"));
    assert!(is_select_like_query("WITH cte AS (SELECT 1) SELECT * FROM cte"));
    assert!(!is_select_like_query("INSERT INTO users VALUES (1)"));

    assert!(is_destructive_query("DROP TABLE users;").is_some());
    assert!(is_destructive_query("TRUNCATE TABLE logs;").is_some());
    assert!(is_destructive_query("DELETE FROM users;").is_some());
    assert!(is_destructive_query("DELETE FROM users WHERE id = 1;").is_none());
}

#[tokio::test]
async fn test_sqlite_driver_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("sample.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());

    let pool = SqlitePoolOptions::new().connect(&db_url).await.unwrap();
    sqlx::query(
        "CREATE TABLE users (
            id INTEGER PRIMARY KEY,
            email TEXT NOT NULL UNIQUE,
            age INTEGER DEFAULT 20
        );
        CREATE VIEW v_users AS SELECT id, email FROM users;
        INSERT INTO users (id, email, age) VALUES (1, 'alice@example.com', 30), (2, 'bob@example.com', NULL);",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let mut profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    profile.name = "test-sqlite".to_string();
    profile.database = db_path.to_string_lossy().to_string();

    let driver = connect_driver(&profile).await.unwrap();
    driver.ping().await.unwrap();

    let schemas = driver.list_schemas().await.unwrap();
    assert!(schemas.contains(&"main".to_string()));

    let tables = driver.list_tables("main").await.unwrap();
    assert!(tables.iter().any(|t| t.name == "users" && t.table_type == "TABLE"));
    assert!(tables.iter().any(|t| t.name == "v_users" && t.table_type == "VIEW"));

    let detail = driver.describe_table("main", "users").await.unwrap();
    assert_eq!(detail.columns.len(), 3);
    assert!(detail.columns[0].is_pk);
    assert_eq!(detail.columns[1].name, "email");
    assert!(!detail.columns[1].nullable);
    assert!(!detail.indexes.is_empty());

    let preview = driver.preview_table("main", "users", 100).await.unwrap();
    assert!(preview.is_select);
    assert_eq!(preview.columns, vec!["id", "email", "age"]);
    assert_eq!(preview.rows.len(), 2);
    assert_eq!(preview.rows[1][2], "NULL");

    let dml = driver
        .execute_query("UPDATE users SET age = 31 WHERE id = 1")
        .await
        .unwrap();
    assert!(!dml.is_select);
    assert_eq!(dml.affected_rows, 1);
}

#[test]
fn test_tui_rendering_smoke() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();

    // 1. 연결 관리자 화면 렌더링
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // 2. 도움말 모달 렌더링
    app.modal = ModalState::Help;
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // 3. 워크스페이스 3분할 화면 렌더링
    app.modal = ModalState::None;
    app.screen = Screen::Workspace;
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
}

#[tokio::test]
async fn test_ctrl_enter_executes_current_line_and_ctrl_r_executes_all() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("exec_test.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let pool = SqlitePoolOptions::new().connect(&db_url).await.unwrap();
    sqlx::query("CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT); INSERT INTO items VALUES (1, 'one'), (2, 'two');")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let mut profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    profile.name = "exec-sqlite".to_string();
    profile.database = db_path.to_string_lossy().to_string();
    let driver = connect_driver(&profile).await.unwrap();

    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.driver = Some(driver);

    app.editor_mut()
        .set_text("SELECT label FROM items WHERE id = 1;\nSELECT label FROM items WHERE id = 2;");
    // 커서를 두 번째 줄(id = 2)로 이동
    app.editor_mut().cursor_row = 1;
    assert_eq!(
        app.editor().current_line(),
        "SELECT label FROM items WHERE id = 2;"
    );

    // Ctrl+Enter -> 현재 라인만 실행
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    app.process_async_events();
    let res = app.query_result.as_ref().unwrap();
    assert_eq!(res.rows.len(), 1);
    assert_eq!(res.rows[0][0], "two");

    // 3. 멀티라인 포맷팅된 Statement 중 커서가 포함된 Statement 전체가 실행되는지 검증
    app.editor_mut().set_text(
        "SELECT label\nFROM items\nWHERE label = 'a;b';\n\nSELECT label\nFROM items\nWHERE id = 2;",
    );
    // 두 번째 문장의 WHERE id = 2; 줄에 커서 위치
    app.editor_mut().cursor_row = 6;
    assert_eq!(
        app.editor().current_statement(),
        "SELECT label\nFROM items\nWHERE id = 2;"
    );
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    app.process_async_events();
    let res_stmt = app.query_result.as_ref().unwrap();
    assert_eq!(res_stmt.rows.len(), 1);
    assert_eq!(res_stmt.rows[0][0], "two");

    // Alt+R -> 전체 SQL 실행 (단일 SELECT가 아닌 경우나 멀티라인 쿼리 확인)
    app.editor_mut()
        .set_text("SELECT label\nFROM items\nORDER BY id;");
    app.editor_mut().cursor_row = 0;
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    app.process_async_events();
    let res_all = app.query_result.as_ref().unwrap();
    assert_eq!(res_all.rows.len(), 2);
    assert_eq!(res_all.rows[0][0], "one");
    assert_eq!(res_all.rows[1][0], "two");
}

#[test]
fn test_multi_editor_tabs_and_session_persistence() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();

    let mut ora_profile = ConnectionProfile::new_template(DatabaseKind::Oracle);
    ora_profile.name = "ora-prod".to_string();
    let mut sq_profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    sq_profile.name = "sq-local".to_string();

    {
        let mut app = App::new(store.clone());
        app.screen = Screen::Workspace;
        app.focus = FocusPane::MainPanel;
        app.active_profile = Some(ora_profile.clone());
        app.editor_mut().set_text("SELECT 1 FROM DUAL;");

        // Alt+N으로 새 탭 추가 후 두 번째 탭에 SQL 입력
        app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::ALT));
        assert_eq!(app.editors.len(), 2);
        assert_eq!(app.active_editor_tab, 1);
        app.editor_mut().set_text("SELECT 2 FROM DUAL;");

        // F7로 세 번째 탭 추가
        app.handle_key(key(KeyCode::F(7)));
        assert_eq!(app.editors.len(), 3);
        assert_eq!(app.active_editor_tab, 2);
        app.editor_mut().set_text("SELECT 3 FROM DUAL;");

        // Alt+P로 두 번째 탭으로 이동 후 App 종료(Drop)
        app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::ALT));
        assert_eq!(app.active_editor_tab, 1);
    }

    // 1. SQLite 프로파일을 열면 Oracle 쿼리가 섞이지 않고 새 빈 세션으로 시작해야 함
    let mut app2 = App::new(store.clone());
    app2.active_profile = Some(sq_profile.clone());
    app2.load_editor_session_for_profile(&sq_profile.id);
    assert_eq!(app2.editors.len(), 1);
    assert_eq!(app2.editor().text(), "");
    app2.editor_mut().set_text("SELECT * FROM sqlite_master;");
    app2.save_editor_session();

    // 2. 다시 Oracle 프로파일을 열면 Oracle의 3개 탭과 활성 탭(1)이 그대로 복원됨
    app2.active_profile = Some(ora_profile.clone());
    app2.load_editor_session_for_profile(&ora_profile.id);
    assert_eq!(app2.editors.len(), 3);
    assert_eq!(app2.active_editor_tab, 1);
    assert_eq!(app2.editors[0].state.text(), "SELECT 1 FROM DUAL;");
    assert_eq!(app2.editors[1].state.text(), "SELECT 2 FROM DUAL;");
    assert_eq!(app2.editors[2].state.text(), "SELECT 3 FROM DUAL;");

    // Alt+W로 현재 탭(SQL 2) 닫기
    app2.screen = Screen::Workspace;
    app2.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::ALT));
    assert_eq!(app2.editors.len(), 2);
    assert_eq!(app2.editor().text(), "SELECT 3 FROM DUAL;");

    // 브라우저/Antigravity 충돌 회피 기본 단축키(Alt+P/E 탭 전환, Alt+G 모드 전환, Alt+K 도움말, Alt+X 연결목록) 확인
    app2.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::ALT));
    assert_eq!(app2.active_editor_tab, 0);
    app2.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::ALT));
    assert_eq!(app2.active_editor_tab, 1);
    app2.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::ALT));
    assert_eq!(app2.settings.editor_mode, EditorMode::Vim);
    app2.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::ALT));
    assert!(matches!(app2.modal, ModalState::Help));
    app2.handle_key(key(KeyCode::Esc));
    app2.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT));
    assert_eq!(app2.screen, Screen::Connections);
}

#[tokio::test]
async fn test_automatic_query_paging_across_pages() {
    // 1. Dialect별 페이징 SQL 생성 검증
    assert!(build_paged_query(DatabaseKind::Postgres, "SELECT * FROM t;", 1, 100)
        .unwrap()
        .contains("LIMIT 101 OFFSET 100"));
    assert!(build_paged_query(DatabaseKind::Oracle, "SELECT * FROM t;", 2, 100)
        .unwrap()
        .contains("OFFSET 200 ROWS FETCH NEXT 101 ROWS ONLY"));
    assert!(build_paged_query(DatabaseKind::Sqlite, "SELECT * FROM t LIMIT 5;", 0, 100).is_none());

    // 2. 250건 SQLite 테이블로 자동 페이징 E2E 검증
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("paging.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let pool = SqlitePoolOptions::new().connect(&db_url).await.unwrap();
    sqlx::query("CREATE TABLE big (id INTEGER PRIMARY KEY);")
        .execute(&pool)
        .await
        .unwrap();
    for i in 1..=250 {
        sqlx::query("INSERT INTO big (id) VALUES (?)")
            .bind(i)
            .execute(&pool)
            .await
            .unwrap();
    }
    pool.close().await;

    let mut profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    profile.name = "paging-sqlite".to_string();
    profile.database = db_path.to_string_lossy().to_string();
    let driver = connect_driver(&profile).await.unwrap();

    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.driver = Some(driver);
    app.result_page_size = 100;

    app.editor_mut().set_text("SELECT id FROM big ORDER BY id;");
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT));
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    app.process_async_events();

    let p1 = app.query_result.as_ref().unwrap();
    assert_eq!(app.result_page, 0);
    assert_eq!(p1.rows.len(), 100);
    assert_eq!(p1.rows[0][0], "1");
    assert_eq!(p1.rows[99][0], "100");
    assert!(p1.has_more);

    // 결과 패널에서 ']'로 Page 2 이동
    app.focus = FocusPane::Results;
    app.handle_key(key(KeyCode::Char(']')));
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    app.process_async_events();

    let p2 = app.query_result.as_ref().unwrap();
    assert_eq!(app.result_page, 1);
    assert_eq!(p2.rows.len(), 100);
    assert_eq!(p2.rows[0][0], "101");
    assert_eq!(p2.rows[99][0], "200");
    assert!(p2.has_more);

    // ']'로 Page 3 이동 (마지막 50건)
    app.handle_key(key(KeyCode::Char(']')));
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    app.process_async_events();

    let p3 = app.query_result.as_ref().unwrap();
    assert_eq!(app.result_page, 2);
    assert_eq!(p3.rows.len(), 50);
    assert_eq!(p3.rows[0][0], "201");
    assert_eq!(p3.rows[49][0], "250");
    assert!(!p3.has_more);

    // '['로 Page 2 복귀
    app.handle_key(key(KeyCode::Char('[')));
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    app.process_async_events();
    assert_eq!(app.result_page, 1);
}

#[test]
fn test_settings_modal_language_switch_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    assert_eq!(app.settings.language, Language::En);

    // Alt+U로 환경설정 창 열기
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::ALT));
    assert!(matches!(
        app.modal,
        ModalState::Settings {
            active_field: 0,
            capturing_key: false
        }
    ));

    // Right 키로 한국어(Ko) 전환
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.settings.language, Language::Ko);

    // Down 2번으로 페이지 크기(field 2)로 이동 후 Right 키로 200으로 변경
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.settings.preview_limit, 200);
    assert_eq!(app.result_page_size, 200);

    // 영어 UI 렌더링 스모크 테스트
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // Enter로 닫기
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(app.modal, ModalState::None));

    // 재실행 시 한국어 설정 및 페이지 크기 유지 확인
    let app2 = App::new(store);
    assert_eq!(app2.settings.language, Language::Ko);
    assert_eq!(app2.settings.preview_limit, 200);
}

#[test]
fn test_sqlite_file_open_dialog_selection_and_cancel() {
    let tmp = TempDir::new().unwrap();
    let sub_dir = tmp.path().join("data");
    std::fs::create_dir_all(&sub_dir).unwrap();
    let db_file = sub_dir.join("my_app.db");
    std::fs::write(&db_file, b"").unwrap();

    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);

    // 'n' 으로 연결 추가 폼 열고 SQLite 선택 (Postgres -> Mysql -> Sqlite)
    app.handle_key(key(KeyCode::Char('n')));
    app.handle_key(key(KeyCode::Right));
    app.handle_key(key(KeyCode::Right));
    if let ModalState::ConnectionForm(ref mut form) = app.modal {
        assert_eq!(form.profile.kind, DatabaseKind::Sqlite);
        form.profile.database = tmp.path().to_string_lossy().to_string();
    } else {
        panic!("Expected ConnectionForm");
    }

    // Ctrl+O 로 FilePicker 열기
    app.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    assert!(matches!(app.modal, ModalState::FilePicker(_)));

    // 렌더링 스모크 테스트
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // 'data' 디렉터리로 이동해 Enter로 진입
    if let ModalState::FilePicker(ref mut picker) = app.modal {
        let data_idx = picker
            .entries
            .iter()
            .position(|e| e.name == "data" && e.is_dir)
            .unwrap();
        picker.selected = data_idx;
    }
    app.handle_key(key(KeyCode::Enter));

    // 'my_app.db' 선택 후 Enter -> ConnectionForm으로 복귀하며 경로와 이름 자동 채움
    if let ModalState::FilePicker(ref mut picker) = app.modal {
        let file_idx = picker
            .entries
            .iter()
            .position(|e| e.name == "my_app.db" && !e.is_dir)
            .unwrap();
        picker.selected = file_idx;
    }
    app.handle_key(key(KeyCode::Enter));

    match &app.modal {
        ModalState::ConnectionForm(form) => {
            assert_eq!(form.profile.database, db_file.to_string_lossy());
            assert_eq!(form.profile.name, "my_app");
        }
        other => panic!("Expected ConnectionForm, got {:?}", std::mem::discriminant(other)),
    }
}

#[test]
fn test_vim_visual_block_selection_and_sql_formatting() {
    let mut ed = SqlEditorState::new(EditorMode::Vim);
    ed.set_text("select id, name from users where active = 1 and age > 20;");

    // 1. Ctrl+B (App에서 호출하는 format_sql_or_selection) 전체 포맷팅 검증
    ed.format_sql_or_selection();
    let formatted = ed.text();
    assert!(formatted.contains("SELECT\n  id,\n  name\nFROM users\nWHERE active = 1\n  AND age > 20;"));

    // 2. v 키로 문자 단위 Visual 블럭 선택 후 d 로 삭제
    ed.set_text("SELECT alpha, beta FROM t;");
    ed.handle_key(key(KeyCode::Char('f')));
    ed.handle_key(key(KeyCode::Char('a'))); // 'alpha' 시작
    ed.handle_key(key(KeyCode::Char('v')));
    assert_eq!(ed.vim_submode, VimSubMode::Visual);
    ed.handle_key(key(KeyCode::Char('e'))); // 'alpha' 끝까지 선택
    assert!(ed.selection_bounds().is_some());
    ed.handle_key(key(KeyCode::Char('d')));
    assert_eq!(ed.vim_submode, VimSubMode::Normal);
    assert_eq!(ed.text(), "SELECT  beta FROM t;");

    // 3. V 키로 줄 단위 VisualLine 선택 후 y -> p 복사/붙여넣기
    ed.set_text("SELECT 1;\nSELECT 2;");
    ed.handle_key(key(KeyCode::Char('V')));
    assert_eq!(ed.vim_submode, VimSubMode::VisualLine);
    ed.handle_key(key(KeyCode::Char('y')));
    assert_eq!(ed.vim_submode, VimSubMode::Normal);
    ed.handle_key(key(KeyCode::Char('p')));
    assert_eq!(ed.text(), "SELECT 1;\nSELECT 1;\nSELECT 2;");

    // 4. App 레벨 Alt+F 단축키 및 Visual 하이라이트 렌더링 스모크 테스트
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.settings.editor_mode = EditorMode::Vim;
    app.editor_mut().set_mode(EditorMode::Vim);
    app.editor_mut().set_text("select a,b from tbl where x=1;");
    app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT));
    assert!(app.editor().text().starts_with("SELECT\n"));

    app.handle_key(key(KeyCode::Char('v')));
    app.handle_key(key(KeyCode::Char('j')));
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
}

#[test]
fn test_vim_app_level_ct_dt_shift_j_count_indent_and_bracket() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.settings.editor_mode = EditorMode::Vim;
    app.editor_mut().set_mode(EditorMode::Vim);

    // 1. App 레벨에서 ct; 가 연결 화면('c')으로 튕기지 않고 정상 동작하는지 확인
    app.editor_mut().set_text("SELECT old_col FROM dual;");
    app.handle_key(key(KeyCode::Char('w')));
    app.handle_key(key(KeyCode::Char('c')));
    assert_eq!(app.screen, Screen::Workspace);
    app.handle_key(key(KeyCode::Char('t')));
    app.handle_key(key(KeyCode::Char(';')));
    assert_eq!(app.editor().vim_submode, VimSubMode::Insert);
    for ch in "1".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.editor().text(), "SELECT 1;");

    // 2. Shift-J (줄 합치기), >> / << (들여쓰기), % (괄호 매칭), ~ (대소문자 전환), 카운트(2j)
    app.editor_mut().set_text("SELECT (\n  id\n)\nFROM users;");
    app.handle_key(key(KeyCode::Char('J')));
    assert_eq!(app.editor().text(), "SELECT ( id\n)\nFROM users;");

    app.handle_key(key(KeyCode::Char('>')));
    app.handle_key(key(KeyCode::Char('>')));
    assert!(app.editor().lines[0].starts_with("  SELECT"));
    app.handle_key(key(KeyCode::Char('<')));
    app.handle_key(key(KeyCode::Char('<')));
    assert!(app.editor().lines[0].starts_with("SELECT"));

    app.handle_key(key(KeyCode::Char('0')));
    app.handle_key(key(KeyCode::Char('f')));
    app.handle_key(key(KeyCode::Char('(')));
    app.handle_key(key(KeyCode::Char('%')));
    assert_eq!(app.editor().cursor_row, 1);

    // 3. daw (around word 삭제)
    app.editor_mut().set_text("SELECT alpha beta FROM t;");
    app.handle_key(key(KeyCode::Char('w')));
    app.handle_key(key(KeyCode::Char('d')));
    app.handle_key(key(KeyCode::Char('a')));
    app.handle_key(key(KeyCode::Char('w')));
    assert_eq!(app.editor().text(), "SELECT beta FROM t;");
}

#[test]
fn test_mouse_drag_select_and_copy_in_editor_and_results() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.editor_mut().set_text("SELECT id, name FROM users;");
    app.query_result = Some(rdbclient::db::QueryResult {
        columns: vec!["id".to_string(), "name".to_string()],
        rows: vec![
            vec!["1".to_string(), "alice".to_string()],
            vec!["2".to_string(), "bob".to_string()],
        ],
        affected_rows: 2,
        elapsed_ms: 5,
        is_select: true,
        has_more: false,
    });

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // 1. SQL 에디터 텍스트 영역에서 'SELECT' 드래그 선택 및 복사
    let ed_rect = app.layout_rects.editor_text;
    let start_x = ed_rect.x + 6;
    let end_x = ed_rect.x + 6 + 5; // 'S'..='T'
    let y = ed_rect.y;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: start_x,
        row: y,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: end_x,
        row: y,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: end_x,
        row: y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.last_copied.as_deref(), Some("SELECT"));

    // 2. Results 테이블 영역에서 1~2행 드래그 선택 및 복사
    let res_rect = app.layout_rects.results_rows;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: res_rect.x + 1,
        row: res_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: res_rect.x + 1,
        row: res_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: res_rect.x + 1,
        row: res_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.last_copied.as_deref(), Some("1\talice\n2\tbob"));
}

#[test]
fn test_db_sql_help_search_and_insert() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.active_profile = Some(ConnectionProfile::new_template(DatabaseKind::Oracle));

    // Opt+H (Alt+H) 로 SQL 도움말 모달 열기
    app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT));
    assert!(matches!(app.modal, ModalState::SqlHelp { .. }));

    // 'nvl' 검색어 입력 -> Oracle NVL/NVL2 필터링 확인
    for ch in "nvl".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    let backend = TestBackend::new(110, 34);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // Oracle JOIN / (+) 검색 확인
    assert!(!rdbclient::sql_help::search_sql_help(
        Some(DatabaseKind::Oracle),
        false,
        "join"
    )
    .iter()
    .filter(|e| e.db == Some(DatabaseKind::Oracle))
    .collect::<Vec<_>>()
    .is_empty());

    // Enter 로 예제 SQL을 에디터에 삽입
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(app.modal, ModalState::None));
    assert!(app.editor().text().contains("NVL("));

    // 다시 Opt+H 열고 Tab으로 전체 DB 검색 전환 후 'jsonb' 검색
    app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT));
    app.handle_key(key(KeyCode::Tab));
    for ch in "jsonb".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.editor().text().contains("payload"));
}

#[test]
fn test_sql_autocomplete_tables_columns_aliases_and_ui() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;

    app.tables_by_schema.insert(
        "public".to_string(),
        vec![
            rdbclient::db::TableSummary {
                schema: "public".to_string(),
                name: "users".to_string(),
                table_type: "TABLE".to_string(),
            },
            rdbclient::db::TableSummary {
                schema: "public".to_string(),
                name: "orders".to_string(),
                table_type: "TABLE".to_string(),
            },
        ],
    );
    app.columns_by_table.insert(
        "public.users".to_string(),
        vec![
            rdbclient::db::ColumnInfo {
                name: "id".to_string(),
                data_type: "INT".to_string(),
                nullable: false,
                is_pk: true,
                default_value: None,
            },
            rdbclient::db::ColumnInfo {
                name: "email".to_string(),
                data_type: "TEXT".to_string(),
                nullable: false,
                is_pk: false,
                default_value: None,
            },
        ],
    );

    // 1. FROM 뒤에서 테이블 자동완성 ('us' -> 'users')
    app.editor_mut().set_text("SELECT * FROM us");
    app.editor_mut().cursor_col = "SELECT * FROM us".len();
    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL));
    assert!(app.autocomplete.is_some());
    assert_eq!(app.autocomplete.as_ref().unwrap().items[0].label, "users");

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    app.handle_key(key(KeyCode::Tab));
    assert!(app.autocomplete.is_none());
    assert_eq!(app.editor().text(), "SELECT * FROM users");

    // 2. 별칭(u.em -> u.email) 자동완성
    app.editor_mut().set_text("SELECT * FROM users u WHERE u.em");
    app.editor_mut().cursor_col = "SELECT * FROM users u WHERE u.em".len();
    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL));
    assert!(app.autocomplete.is_some());
    assert_eq!(app.autocomplete.as_ref().unwrap().items[0].label, "email");
    app.handle_key(key(KeyCode::Tab));
    assert_eq!(app.editor().text(), "SELECT * FROM users u WHERE u.email");

    // 3. FROM 뒤 빈 접두어에서는 테이블만 최우선 추천, WHERE 뒤에서는 컬럼 최우선 추천
    app.editor_mut().set_text("SELECT * FROM ");
    app.editor_mut().cursor_col = "SELECT * FROM ".len();
    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL));
    assert_eq!(
        app.autocomplete.as_ref().unwrap().items[0].kind,
        rdbclient::autocomplete::CompletionKind::Table
    );
    app.handle_key(key(KeyCode::Esc));

    app.editor_mut().set_text("SELECT * FROM users WHERE ");
    app.editor_mut().cursor_col = "SELECT * FROM users WHERE ".len();
    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL));
    assert_eq!(
        app.autocomplete.as_ref().unwrap().items[0].kind,
        rdbclient::autocomplete::CompletionKind::Column
    );
}

#[tokio::test]
async fn test_read_only_guard_and_transaction_rollback_commit() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("tx_test.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let pool = SqlitePoolOptions::new().connect(&db_url).await.unwrap();
    sqlx::query("CREATE TABLE accounts (id INTEGER PRIMARY KEY, bal INTEGER); INSERT INTO accounts VALUES (1, 100);")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    // 1. Read-Only 프로파일에서는 INSERT/UPDATE 차단 확인
    let mut ro_profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    ro_profile.name = "ro-sqlite".to_string();
    ro_profile.database = db_path.to_string_lossy().to_string();
    ro_profile.read_only = true;
    let driver_ro = connect_driver(&ro_profile).await.unwrap();

    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.active_profile = Some(ro_profile);
    app.driver = Some(driver_ro.clone());
    app.editor_mut().set_text("UPDATE accounts SET bal = 999 WHERE id = 1;");
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT));
    assert!(matches!(
        app.modal,
        ModalState::Message { is_error: true, .. }
    ));

    // 2. Auto-Commit OFF -> UPDATE -> ROLLBACK 시 데이터 원복, COMMIT 시 반영 확인
    driver_ro.set_auto_commit(false).await.unwrap();
    driver_ro
        .execute_query("UPDATE accounts SET bal = 500 WHERE id = 1")
        .await
        .unwrap();
    driver_ro.rollback().await.unwrap();

    let after_rb = driver_ro
        .execute_query("SELECT bal FROM accounts WHERE id = 1")
        .await
        .unwrap();
    assert_eq!(after_rb.rows[0][0], "100");

    driver_ro
        .execute_query("UPDATE accounts SET bal = 777 WHERE id = 1")
        .await
        .unwrap();
    driver_ro.commit().await.unwrap();

    let after_cm = driver_ro
        .execute_query("SELECT bal FROM accounts WHERE id = 1")
        .await
        .unwrap();
    assert_eq!(after_cm.rows[0][0], "777");
}

#[tokio::test]
async fn test_table_ddl_export_and_save_location_dialog_box() {
    let tmp = TempDir::new().unwrap();
    let export_dir = tmp.path().join("ddl_out");
    std::fs::create_dir_all(&export_dir).unwrap();

    let db_path = tmp.path().join("ddl_test.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let pool = SqlitePoolOptions::new().connect(&db_url).await.unwrap();
    sqlx::query("CREATE TABLE products (id INTEGER PRIMARY KEY, sku TEXT NOT NULL UNIQUE, price REAL);")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let mut profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    profile.name = "ddl-sqlite".to_string();
    profile.database = db_path.to_string_lossy().to_string();
    let driver = connect_driver(&profile).await.unwrap();

    // 1. DbDriver::get_table_ddl 확인
    let ddl = driver.get_table_ddl("main", "products").await.unwrap();
    assert!(ddl.contains("CREATE TABLE products"));

    // 2. Structure 탭에서 'x' 눌러 DDL 내보내기 모달 열고 Alt+O로 SavePathPicker 열기
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.main_tab = rdbclient::app::MainTab::Structure;
    app.driver = Some(driver.clone());
    app.current_table_detail = Some(driver.describe_table("main", "products").await.unwrap());

    app.handle_key(key(KeyCode::Char('x')));
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    app.process_async_events();
    assert!(matches!(app.modal, ModalState::SaveSqlFile { .. }));

    // Alt+O -> SavePathPicker 열기
    app.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT));
    assert!(matches!(app.modal, ModalState::SavePathPicker(_)));

    // 렌더링 스모크 테스트
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // 'ddl_out' 폴더로 이동 후 's'로 해당 폴더 선택
    if let ModalState::SavePathPicker(ref mut picker) = app.modal {
        picker.current_dir = tmp.path().to_path_buf();
        picker.reload();
        let idx = picker
            .entries
            .iter()
            .position(|e| e.name == "ddl_out" && e.is_dir)
            .unwrap();
        picker.selected = idx;
    }
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(key(KeyCode::Char('s')));

    let expected_path = export_dir.join("products_ddl.sql");
    match &app.modal {
        ModalState::SaveSqlFile { path, .. } => {
            assert_eq!(path, &expected_path.to_string_lossy());
        }
        _ => panic!("Expected SaveSqlFile modal"),
    }

    // Enter로 실제 파일 저장
    app.handle_key(key(KeyCode::Enter));
    let written = std::fs::read_to_string(&expected_path).unwrap();
    assert!(written.contains("CREATE TABLE products"));
}

#[tokio::test]
async fn test_explain_query_plan_action() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("explain.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let pool = SqlitePoolOptions::new().connect(&db_url).await.unwrap();
    sqlx::query("CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER);")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let mut profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    profile.name = "exp-sqlite".to_string();
    profile.database = db_path.to_string_lossy().to_string();
    let driver = connect_driver(&profile).await.unwrap();

    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.driver = Some(driver);
    app.editor_mut().set_text("SELECT * FROM orders WHERE id = 1;");

    // Alt+I -> ExplainQuery
    app.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT));
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    app.process_async_events();

    let res = app.query_result.as_ref().unwrap();
    assert!(res.is_select);
    assert!(!res.rows.is_empty());
}

#[test]
fn test_explorer_realtime_table_filter() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::Explorer;
    app.schemas = vec!["public".to_string()];
    app.expanded_schemas.insert("public".to_string());
    app.tables_by_schema.insert(
        "public".to_string(),
        vec![
            rdbclient::db::TableSummary {
                schema: "public".to_string(),
                name: "users".to_string(),
                table_type: "TABLE".to_string(),
            },
            rdbclient::db::TableSummary {
                schema: "public".to_string(),
                name: "orders".to_string(),
                table_type: "TABLE".to_string(),
            },
            rdbclient::db::TableSummary {
                schema: "public".to_string(),
                name: "user_sessions".to_string(),
                table_type: "TABLE".to_string(),
            },
        ],
    );
    app.rebuild_explorer_items();
    assert_eq!(app.explorer_items.len(), 4); // public + 3 tables

    // '/' 로 필터 모드 진입 후 "user" 입력 -> public + users + user_sessions (3개)
    app.handle_key(key(KeyCode::Char('/')));
    assert!(app.explorer_filter_active);
    for ch in "user".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    assert_eq!(app.explorer_items.len(), 3);

    // 렌더링 스모크 테스트
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // Enter 로 필터 확정 후 Esc로 필터 해제
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.explorer_filter_active);
    assert_eq!(app.explorer_items.len(), 3);

    app.handle_key(key(KeyCode::Esc));
    assert!(app.explorer_filter.is_empty());
    assert_eq!(app.explorer_items.len(), 4);
}

#[test]
fn test_custom_keybindings_in_settings_and_persistence() {
    use rdbclient::app::MainTab;
    use rdbclient::config::{KeyAction, KeymapPreset};

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    assert_eq!(app.main_tab, MainTab::Editor);
    assert_eq!(app.settings.keymap_preset, KeymapPreset::AntigravityRemote);

    // 1. 기본값(AntigravityRemote)에서는 Ctrl+T가 브라우저 새 탭과 충돌하므로 탭 전환을 가로채지 않음
    app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
    assert_eq!(app.main_tab, MainTab::Editor);

    // 대신 Alt+T가 탭 전환으로 동작함
    app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::ALT));
    assert_eq!(app.main_tab, MainTab::Structure);
    app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::ALT));
    assert_eq!(app.main_tab, MainTab::Editor);

    // 2. Alt+U로 설정 모달을 열고, 프리셋(field 3)을 macOS -> Linux -> Windows -> AntigravityRemote 순환 검증
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::ALT));
    assert!(matches!(
        app.modal,
        ModalState::Settings {
            active_field: 0,
            capturing_key: false
        }
    ));
    for _ in 0..3 {
        app.handle_key(key(KeyCode::Down));
    }
    // Right -> MacOs (Ctrl+T)
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.settings.keymap_preset, KeymapPreset::MacOs);
    assert_eq!(app.settings.keybindings.toggle_main_tab.display(), "Ctrl+T");
    // Right -> Linux (F2, F5)
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.settings.keymap_preset, KeymapPreset::Linux);
    assert_eq!(app.settings.keybindings.toggle_main_tab.display(), "F2");
    assert_eq!(app.settings.keybindings.run_all.display(), "F5");
    // Right -> Windows (Ctrl+Enter for RunLine, Alt+Q for Quit)
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.settings.keymap_preset, KeymapPreset::Windows);
    assert_eq!(app.settings.keybindings.run_line.display(), "Ctrl+Enter");
    assert_eq!(app.settings.keybindings.quit.display(), "Alt+Q");
    // Right -> AntigravityRemote (Alt+T)
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.settings.keymap_preset, KeymapPreset::AntigravityRemote);
    assert_eq!(app.settings.keybindings.toggle_main_tab.display(), "Alt+T");

    // 3. ToggleMainTab(field 5 + toggle_idx)을 Alt+M으로 커스터마이징 -> Custom 프리셋으로 전환
    let toggle_idx = KeyAction::ALL
        .iter()
        .position(|&a| a == KeyAction::ToggleMainTab)
        .unwrap();
    for _ in 0..(2 + toggle_idx) {
        app.handle_key(key(KeyCode::Down));
    }
    // Enter로 키 입력 대기 모드 진입
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(
        app.modal,
        ModalState::Settings {
            capturing_key: true,
            ..
        }
    ));

    // Alt+M 입력 -> 저장되고 대기 모드 해제, 프리셋은 Custom으로 변경
    app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::ALT));
    assert!(matches!(
        app.modal,
        ModalState::Settings {
            capturing_key: false,
            ..
        }
    ));
    assert_eq!(app.settings.keymap_preset, KeymapPreset::Custom);
    assert_eq!(app.settings.keybindings.toggle_main_tab.display(), "Alt+M");

    // 스크롤된 Settings 모달 렌더링 스모크 테스트
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // Esc로 닫기
    app.handle_key(key(KeyCode::Esc));
    assert!(matches!(app.modal, ModalState::None));

    // 4. 재실행 시에도 Custom 프리셋 및 커스텀 단축키(Alt+M)가 유지되고 실제로 동작함
    let mut app2 = App::new(store);
    app2.screen = Screen::Workspace;
    app2.focus = FocusPane::MainPanel;
    assert_eq!(app2.settings.keymap_preset, KeymapPreset::Custom);
    assert_eq!(app2.settings.keybindings.toggle_main_tab.display(), "Alt+M");

    app2.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::ALT));
    assert_eq!(app2.main_tab, MainTab::Structure);

    // 5. 설정에서 기본값 초기화(reset_field) 시 AntigravityRemote(Alt+T)로 복원됨
    app2.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::ALT));
    let reset_field = 5 + KeyAction::ALL.len();
    for _ in 0..reset_field {
        app2.handle_key(key(KeyCode::Down));
    }
    app2.handle_key(key(KeyCode::Enter));
    assert_eq!(app2.settings.keymap_preset, KeymapPreset::AntigravityRemote);
    assert_eq!(app2.settings.keybindings.toggle_main_tab.display(), "Alt+T");
}

#[test]
fn test_results_search_row_detail_and_open_sql_file() {
    use rdbclient::app::FilePickerPurpose;
    use rdbclient::db::QueryResult;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::Results;
    app.query_result = Some(QueryResult {
        columns: vec!["id".to_string(), "name".to_string(), "meta".to_string()],
        rows: vec![
            vec![
                "1".to_string(),
                "Alice".to_string(),
                r#"{"role":"admin","active":true}"#.to_string(),
            ],
            vec![
                "2".to_string(),
                "Bob".to_string(),
                "plain note".to_string(),
            ],
            vec![
                "3".to_string(),
                "Alice2".to_string(),
                "second alice".to_string(),
            ],
        ],
        affected_rows: 3,
        elapsed_ms: 4,
        is_select: true,
        has_more: false,
    });

    // 1. Results '/' 검색 -> "alice" 입력 시 0번 행으로 점프, Enter 확정, n으로 2번 행, N으로 0번 행
    app.handle_key(key(KeyCode::Char('/')));
    assert!(app.result_search_active);
    for ch in "alice".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    assert_eq!(app.result_row, 0);
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.result_search_active);
    assert_eq!(app.result_search, "alice");

    app.handle_key(key(KeyCode::Char('n')));
    assert_eq!(app.result_row, 2);
    app.handle_key(key(KeyCode::Char('N')));
    assert_eq!(app.result_row, 0);

    // 2. Results Enter -> RowDetail 모달 오픈 및 렌더링, Esc 닫기
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(
        app.modal,
        ModalState::RowDetail {
            row_index: 0,
            scroll: 0
        }
    ));
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    app.handle_key(key(KeyCode::Down));
    assert!(matches!(
        app.modal,
        ModalState::RowDetail {
            row_index: 0,
            scroll: 1
        }
    ));
    app.handle_key(key(KeyCode::Esc));
    assert!(matches!(app.modal, ModalState::None));

    // Esc로 검색어 초기화
    app.handle_key(key(KeyCode::Esc));
    assert!(app.result_search.is_empty());

    // 3. SavedQueries에서 [o]로 .sql 파일 열기 다이얼로그 -> .sql 파일 선택 시 에디터 새 탭/현재 탭 로드
    let sql_path = tmp.path().join("report.sql");
    std::fs::write(&sql_path, "SELECT id, name FROM users;\n").unwrap();

    app.focus = FocusPane::MainPanel;
    app.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT));
    assert!(matches!(app.modal, ModalState::SavedQueries { .. }));
    app.handle_key(key(KeyCode::Char('o')));
    if let ModalState::FilePicker(ref mut picker) = app.modal {
        assert!(matches!(picker.purpose, FilePickerPurpose::OpenSqlFile));
        picker.current_dir = tmp.path().to_path_buf();
        picker.reload();
        let idx = picker
            .entries
            .iter()
            .position(|e| !e.is_dir && e.name == "report.sql")
            .unwrap();
        picker.selected = idx;
    } else {
        panic!("Expected FilePicker modal for OpenSqlFile");
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(app.modal, ModalState::None));
    assert_eq!(app.editors[app.active_editor_tab].title, "report.sql");
    assert_eq!(app.editor().text(), "SELECT id, name FROM users;\n");
}

#[test]
fn test_ssh_tunnel_args_and_connection_form_fields() {
    use rdbclient::config::{ConnectionProfile, DatabaseKind};
    use rdbclient::ssh::{build_ssh_args, tunneled_profile};

    let mut profile = ConnectionProfile::new_template(DatabaseKind::Postgres);
    profile.host = "10.0.1.50".to_string();
    profile.port = 5432;
    profile.ssh_enabled = true;
    profile.ssh_host = "bastion.example.com".to_string();
    profile.ssh_port = 2222;
    profile.ssh_user = "ec2-user".to_string();
    profile.ssh_key_path = "~/.ssh/id_ed25519".to_string();

    let args = build_ssh_args(&profile, 51234).unwrap();
    assert!(args.contains(&"-N".to_string()));
    assert!(args.contains(&"127.0.0.1:51234:10.0.1.50:5432".to_string()));
    assert!(args.contains(&"2222".to_string()));
    assert!(args.contains(&"ec2-user@bastion.example.com".to_string()));
    assert!(args.contains(&"-i".to_string()));
    assert!(args.contains(&"--".to_string()));

    // '-' 로 시작하는 SSH 호스트/사용자는 인자 주입 방지를 위해 거부되어야 함
    let mut bad_profile = profile.clone();
    bad_profile.ssh_host = "-oProxyCommand=evil".to_string();
    assert!(build_ssh_args(&bad_profile, 51234).is_err());

    let tunneled = tunneled_profile(&profile, 51234);
    assert_eq!(tunneled.host, "127.0.0.1");
    assert_eq!(tunneled.port, 51234);

    // 연결 생성 폼에서 SSH 터널링 항목 토글 및 입력 후 저장 검증
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    app.handle_key(key(KeyCode::Char('n')));
    assert!(matches!(app.modal, ModalState::ConnectionForm(_)));

    // 9번 필드(SSH 터널링)로 이동 후 Space 토글 -> 10번(SSH 호스트) 입력
    for _ in 0..9 {
        app.handle_key(key(KeyCode::Tab));
    }
    app.handle_key(key(KeyCode::Char(' ')));
    app.handle_key(key(KeyCode::Tab));
    for ch in "bastion.local".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }

    // 렌더링 스모크 테스트
    let backend = TestBackend::new(100, 32);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // Enter 저장 -> 프로필에 SSH 설정 반영
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(app.modal, ModalState::None));
    assert_eq!(app.profiles.len(), 1);
    assert!(app.profiles[0].ssh_enabled);
    assert_eq!(app.profiles[0].ssh_host, "bastion.local");
    assert_eq!(app.profiles[0].ssh_port, 22);
}

#[test]
fn test_query_cancel_and_env_badge() {
    use rdbclient::config::{ConnectionProfile, DatabaseKind, EnvTag};

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;

    // 1. 실행 중 상태에서 Esc 입력 시 is_busy 해제 및 취소 상태 메시지 표시
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let handle = tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        });
        app.is_busy = true;
        app.busy_abort = Some(handle.abort_handle());
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.is_busy);
        assert!(app.busy_abort.is_none());
        assert!(app.status_message.contains("취소") || app.status_message.contains("Cancelled"));
    });

    // 2. 연결 폼에서 환경 태그(14번 필드) -> PROD 설정 및 상단 바 렌더링 스모크 테스트
    app.screen = Screen::Connections;
    app.handle_key(key(KeyCode::Char('n')));
    for _ in 0..14 {
        app.handle_key(key(KeyCode::Tab));
    }
    app.handle_key(key(KeyCode::Char(' '))); // None -> Prod
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.profiles[0].env_tag, EnvTag::Prod);

    let mut prod_profile = ConnectionProfile::new_template(DatabaseKind::Postgres);
    prod_profile.name = "prod-db".to_string();
    prod_profile.env_tag = EnvTag::Prod;
    app.active_profile = Some(prod_profile);
    app.screen = Screen::Workspace;
    let backend = TestBackend::new(110, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
}

#[test]
fn test_phase9_sort_cell_copy_templates_and_history_search() {
    use rdbclient::db::{ColumnInfo, QueryResult, TableSummary};

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;

    // 1. 결과 그리드 컬럼 정렬 (s) & 단일 셀 복사 (c)
    app.focus = FocusPane::Results;
    app.query_result = Some(QueryResult {
        columns: vec!["id".to_string(), "name".to_string()],
        rows: vec![
            vec!["10".to_string(), "Charlie".to_string()],
            vec!["2".to_string(), "Alice".to_string()],
            vec!["NULL".to_string(), "Bob".to_string()],
        ],
        affected_rows: 3,
        elapsed_ms: 2,
        is_select: true,
        has_more: false,
    });
    app.handle_key(key(KeyCode::Char('s'))); // id 오름차순 (숫자 2, 10, NULL)
    let rows = &app.query_result.as_ref().unwrap().rows;
    assert_eq!(rows[0][0], "2");
    assert_eq!(rows[1][0], "10");
    assert_eq!(rows[2][0], "NULL");

    app.handle_key(key(KeyCode::Char('s'))); // id 내림차순 (NULL 뒤, 10, 2)
    let rows = &app.query_result.as_ref().unwrap().rows;
    assert_eq!(rows[0][0], "10");
    assert_eq!(rows[1][0], "2");

    app.handle_key(key(KeyCode::Right)); // name 컬럼으로 이동 후 Y로 셀 복사
    app.handle_key(key(KeyCode::Char('Y')));
    assert_eq!(app.last_copied.as_deref(), Some("Charlie"));

    // 2. 탐색기에서 i / u로 INSERT / UPDATE SQL 템플릿 생성
    app.focus = FocusPane::Explorer;
    app.schemas = vec!["public".to_string()];
    app.expanded_schemas.insert("public".to_string());
    app.tables_by_schema.insert(
        "public".to_string(),
        vec![TableSummary {
            schema: "public".to_string(),
            name: "users".to_string(),
            table_type: "TABLE".to_string(),
        }],
    );
    app.columns_by_table.insert(
        "public.users".to_string(),
        vec![
            ColumnInfo {
                name: "id".to_string(),
                data_type: "int4".to_string(),
                nullable: false,
                default_value: None,
                is_pk: true,
            },
            ColumnInfo {
                name: "email".to_string(),
                data_type: "text".to_string(),
                nullable: false,
                default_value: None,
                is_pk: false,
            },
        ],
    );
    app.rebuild_explorer_items();
    app.explorer_selected = 1; // public.users
    app.handle_key(key(KeyCode::Char('i')));
    assert_eq!(
        app.editor().text(),
        "INSERT INTO public.users (id, email)\nVALUES (?, ?);\n"
    );

    app.focus = FocusPane::Explorer;
    app.handle_key(key(KeyCode::Char('u')));
    assert_eq!(
        app.editor().text(),
        "UPDATE public.users\nSET email = ?\nWHERE id = ?;\n"
    );

    // 3. 히스토리 모달 (Alt+Y)에서 '/' 검색 후 불러오기
    app.history = vec![
        "SELECT * FROM orders".to_string(),
        "SELECT * FROM users WHERE active = true".to_string(),
    ];
    app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::ALT));
    app.handle_key(key(KeyCode::Char('/')));
    for ch in "orders".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    app.handle_key(key(KeyCode::Enter)); // 검색 확정
    app.handle_key(key(KeyCode::Enter)); // 선택 항목 에디터로 로드
    assert_eq!(app.editor().text(), "SELECT * FROM orders");
}

#[test]
fn test_right_border_scrollbar_renders_on_overflow() {
    use rdbclient::db::QueryResult;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;

    // 에디터·탐색기·결과 그리드에 화면 높이를 넘는 다량의 데이터 구성
    let long_sql = (1..=60)
        .map(|i| format!("SELECT {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    app.editor_mut().set_text(&long_sql);
    app.schemas = (1..=40).map(|i| format!("schema_{i}")).collect();
    app.rebuild_explorer_items();
    app.query_result = Some(QueryResult {
        columns: vec!["id".to_string()],
        rows: (1..=50).map(|i| vec![i.to_string()]).collect(),
        affected_rows: 50,
        elapsed_ms: 1,
        is_select: true,
        has_more: false,
    });

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    let buf = terminal.backend().buffer();
    let has_thumb = (0..buf.area.height).any(|y| {
        (0..buf.area.width).any(|x| buf[(x, y)].symbol() == "█")
    });
    assert!(has_thumb, "Expected right-border scrollbar thumb '█' to render");

    // 맨 아래로 스크롤했을 때 트랙의 최하단 칸에도 스크롤바 썸('█')이 도달하는지 검증
    app.explorer_selected = 39;
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    let exp_rect = app.layout_rects.explorer;
    let right_x = exp_rect.x + exp_rect.width - 1;
    let bottom_track_y = exp_rect.y + exp_rect.height - 2;
    assert_eq!(
        terminal.backend().buffer()[(right_x, bottom_track_y)].symbol(),
        "█",
        "Expected scrollbar thumb to reach bottom of explorer track"
    );
}

#[test]
fn test_live_autocomplete_while_typing() {
    use rdbclient::config::EditorMode;
    use rdbclient::db::{ColumnInfo, TableSummary};

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.editor_mut().set_mode(EditorMode::Text);

    app.tables_by_schema.insert(
        "public".to_string(),
        vec![TableSummary {
            schema: "public".to_string(),
            name: "users".to_string(),
            table_type: "TABLE".to_string(),
        }],
    );
    app.columns_by_table.insert(
        "public.users".to_string(),
        vec![ColumnInfo {
            name: "email".to_string(),
            data_type: "text".to_string(),
            nullable: false,
            default_value: None,
            is_pk: false,
        }],
    );

    // Ctrl+Space 없이 타이핑만으로 실시간 추천이 뜨는지 검증: "SELECT * FROM us" -> users 추천
    for ch in "SELECT * FROM us".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    let ac = app
        .autocomplete
        .as_ref()
        .expect("Expected live autocomplete after typing 'us'");
    assert!(ac.items.iter().any(|i| i.label == "users"));

    // Tab으로 수락 후 " u WHERE u." 입력 시 별칭 컬럼(email) 실시간 추천
    app.handle_key(key(KeyCode::Tab));
    assert!(app.autocomplete.is_none());
    for ch in " u WHERE u.".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    let ac2 = app
        .autocomplete
        .as_ref()
        .expect("Expected live autocomplete after typing 'u.'");
    assert!(ac2.items.iter().any(|i| i.label == "email"));
}

#[test]
fn test_autocomplete_enter_setting_default_false_and_toggle() {
    use rdbclient::config::EditorMode;
    use rdbclient::db::TableSummary;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    assert!(!app.settings.autocomplete_enter);

    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.editor_mut().set_mode(EditorMode::Text);
    app.tables_by_schema.insert(
        "public".to_string(),
        vec![TableSummary {
            schema: "public".to_string(),
            name: "users".to_string(),
            table_type: "TABLE".to_string(),
        }],
    );

    // 기본값(false): 자동완성 팝업이 떠 있어도 Enter는 줄바꿈으로 동작해야 함
    for ch in "SELECT * FROM us".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    assert!(app.autocomplete.is_some());
    app.handle_key(key(KeyCode::Enter));
    assert!(app.autocomplete.is_none());
    assert_eq!(app.editor().text(), "SELECT * FROM us\n");

    // 설정 모달(Alt+U) -> 4번 필드(자동완성 Enter 수락)를 Right로 활성화 후 저장
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::ALT));
    for _ in 0..4 {
        app.handle_key(key(KeyCode::Down));
    }
    app.handle_key(key(KeyCode::Right));
    assert!(app.settings.autocomplete_enter);
    app.handle_key(key(KeyCode::Esc));

    // 재실행 시 설정 유지 및 Enter로 자동완성 수락 동작 검증
    let mut app2 = App::new(store);
    assert!(app2.settings.autocomplete_enter);
    app2.screen = Screen::Workspace;
    app2.focus = FocusPane::MainPanel;
    app2.editor_mut().set_mode(EditorMode::Text);
    app2.tables_by_schema.insert(
        "public".to_string(),
        vec![TableSummary {
            schema: "public".to_string(),
            name: "users".to_string(),
            table_type: "TABLE".to_string(),
        }],
    );
    for ch in "SELECT * FROM us".chars() {
        app2.handle_key(key(KeyCode::Char(ch)));
    }
    assert!(app2.autocomplete.is_some());
    app2.handle_key(key(KeyCode::Enter));
    assert!(app2.autocomplete.is_none());
    assert_eq!(app2.editor().text(), "SELECT * FROM users");
}

#[test]
fn test_select_star_join_with_duplicate_column_names_paged() {
    use rdbclient::config::{ConnectionProfile, DatabaseKind};
    use rdbclient::db::{build_paged_query, sqlite::SqliteDriver, DbDriver};

    let join_sql = "SELECT * FROM users u JOIN orders o ON u.id = o.user_id";
    for kind in [
        DatabaseKind::Postgres,
        DatabaseKind::Mysql,
        DatabaseKind::Sqlite,
        DatabaseKind::Oracle,
    ] {
        let paged = build_paged_query(kind, join_sql, 0, 50).unwrap();
        assert!(
            !paged.contains("SELECT * FROM ("),
            "Paged query for {:?} must not wrap in subquery: {}",
            kind,
            paged
        );
    }

    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("join_test.db");
    std::fs::File::create(&db_path).unwrap();
    let mut profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    profile.database = db_path.to_string_lossy().to_string();

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let driver = SqliteDriver::connect(&profile).await.unwrap();
        driver
            .execute_query("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)")
            .await
            .unwrap();
        driver
            .execute_query("CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER, item TEXT)")
            .await
            .unwrap();
        driver
            .execute_query("INSERT INTO users (id, name) VALUES (1, 'Alice')")
            .await
            .unwrap();
        driver
            .execute_query("INSERT INTO orders (id, user_id, item) VALUES (100, 1, 'Book')")
            .await
            .unwrap();

        let paged_sql = build_paged_query(DatabaseKind::Sqlite, join_sql, 0, 50).unwrap();
        let res = driver.execute_query(&paged_sql).await.unwrap();
        assert_eq!(res.columns, vec!["id", "name", "id", "user_id", "item"]);
        assert_eq!(res.rows.len(), 1);
        assert_eq!(res.rows[0], vec!["1", "Alice", "100", "1", "Book"]);
    });
}

#[test]
fn test_text_mode_shift_select_ctrl_a_and_alt_c_copy() {
    use rdbclient::config::EditorMode;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.editor_mut().set_mode(EditorMode::Text);
    app.editor_mut().set_text("SELECT id, name FROM users;");

    // 1. Ctrl+A로 전체 선택 후 Ctrl+C로 복사
    app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(app.last_copied.as_deref(), Some("SELECT id, name FROM users;"));

    // 2. Shift+Right로 부분 선택 후 Alt+C 복사
    app.last_copied = None;
    app.handle_key(key(KeyCode::Home));
    for _ in 0..5 {
        app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    }
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::ALT));
    assert_eq!(app.last_copied.as_deref(), Some("SELECT"));

    // 3. 선택 영역 없이 Alt+C를 누르면 현재 쿼리 전체 복사
    app.last_copied = None;
    app.handle_key(key(KeyCode::Home));
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::ALT));
    assert_eq!(app.last_copied.as_deref(), Some("SELECT id, name FROM users;"));

    // 4. F12로 터미널 마우스 선택 모드 토글 가능
    assert!(app.mouse_capture);
    app.handle_key(key(KeyCode::F(12)));
    assert!(!app.mouse_capture);
    app.handle_key(key(KeyCode::F(12)));
    assert!(app.mouse_capture);
}

#[test]
fn test_comma_separated_from_aliases_autocomplete() {
    use rdbclient::autocomplete::{extract_referenced_tables, suggest_completions};
    use rdbclient::db::ColumnInfo;
    use std::collections::HashMap;

    let sql = "select *\nFROM tb_cust c, TB_ORD o\nWHERE\nc.CUST_ID = o.";
    let refs = extract_referenced_tables(sql);
    assert!(refs.iter().any(|t| t == "tb_cust"));
    assert!(refs.iter().any(|t| t == "TB_ORD"));

    let tables = HashMap::new();
    let mut cols = HashMap::new();
    cols.insert(
        "SCOTT.TB_ORD".to_string(),
        vec![
            ColumnInfo {
                name: "ORD_ID".to_string(),
                data_type: "NUMBER".to_string(),
                nullable: false,
                default_value: None,
                is_pk: true,
            },
            ColumnInfo {
                name: "CUST_ID".to_string(),
                data_type: "NUMBER".to_string(),
                nullable: false,
                default_value: None,
                is_pk: false,
            },
        ],
    );

    let (prefix_len, items) = suggest_completions(sql, &tables, &cols);
    assert_eq!(prefix_len, 0);
    assert!(items.iter().any(|i| i.label == "ORD_ID"));
    assert!(items.iter().any(|i| i.label == "CUST_ID"));
}

#[test]
fn test_single_esc_closes_autocomplete_and_exits_vim_insert() {
    use rdbclient::config::EditorMode;
    use rdbclient::db::TableSummary;
    use rdbclient::editor_state::VimSubMode;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.settings.editor_mode = EditorMode::Vim;
    app.editor_mut().set_mode(EditorMode::Vim);
    app.tables_by_schema.insert(
        "public".to_string(),
        vec![TableSummary {
            schema: "public".to_string(),
            name: "users".to_string(),
            table_type: "TABLE".to_string(),
        }],
    );

    // VIM Insert 모드 진입 후 타이핑 -> 실시간 자동완성 팝업 표시
    app.handle_key(key(KeyCode::Char('i')));
    assert_eq!(app.editor().vim_submode, VimSubMode::Insert);
    for ch in "SELECT * FROM us".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    assert!(app.autocomplete.is_some());

    // Esc를 한 번만 눌러도 자동완성 닫힘 + VIM Normal 모드 전환이 동시에 이뤄져야 함
    app.handle_key(key(KeyCode::Esc));
    assert!(app.autocomplete.is_none());
    assert_eq!(app.editor().vim_submode, VimSubMode::Normal);
}

#[test]
fn test_editor_mouse_scroll_independent_of_cursor() {
    use crossterm::event::{MouseEvent, MouseEventKind};

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;

    let long_sql = (1..=60)
        .map(|i| format!("SELECT {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    app.editor_mut().set_text(&long_sql);
    app.editor_mut().cursor_row = 0;

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    let ed_rect = app.layout_rects.editor_text;
    for _ in 0..10 {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: ed_rect.x + 2,
            row: ed_rect.y + 1,
            modifiers: KeyModifiers::NONE,
        });
    }
    let scrolled = app.editor().scroll_row;
    assert!(scrolled >= 20, "Expected mouse scroll past cursor, got {scrolled}");

    // 다시 렌더링해도 커서(0행) 위치로 되돌아가지 않아야 함
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    assert_eq!(app.editor().scroll_row, scrolled);

    // 키보드 이동 시에는 다시 커서 위치로 뷰포트가 따라와야 함
    app.handle_key(key(KeyCode::Down));
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    assert_eq!(app.editor().scroll_row, 1);
}

#[test]
fn test_vim_slash_search_and_colon_commands() {
    use rdbclient::config::EditorMode;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.settings.editor_mode = EditorMode::Vim;
    app.editor_mut().set_mode(EditorMode::Vim);
    app.editor_mut()
        .set_text("SELECT id\nFROM users\nWHERE id = 1\nORDER BY id;");

    // 1. VIM Normal 모드에서 '/id' 검색 -> Enter 확정 -> n/N 순환
    app.handle_key(key(KeyCode::Char('/')));
    assert!(matches!(app.vim_cmdline, Some(('/', _))));
    for ch in "id".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.vim_cmdline.is_none());
    assert_eq!(app.editor().cursor_row, 0);

    app.handle_key(key(KeyCode::Char('n')));
    assert_eq!(app.editor().cursor_row, 2);
    app.handle_key(key(KeyCode::Char('n')));
    assert_eq!(app.editor().cursor_row, 3);
    app.handle_key(key(KeyCode::Char('N')));
    assert_eq!(app.editor().cursor_row, 2);

    // 2. ':w <path>' 로 파일 저장 및 ':e <path>' 로 파일 불러오기
    let out_file = tmp.path().join("vim_saved.sql");
    let w_cmd = format!(":w {}", out_file.to_string_lossy());
    for ch in w_cmd.chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(
        std::fs::read_to_string(&out_file).unwrap(),
        "SELECT id\nFROM users\nWHERE id = 1\nORDER BY id;"
    );

    // ':tabnew' 후 ':e <path>' 로 불러오기
    for ch in ":tabnew".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.editors.len(), 2);

    let e_cmd = format!(":e {}", out_file.to_string_lossy());
    for ch in e_cmd.chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.editors[app.active_editor_tab].title, "vim_saved.sql");
    assert!(app.editor().text().contains("FROM users"));

    // ':q!' 로 종료 플래그 확인
    for ch in ":q!".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.should_quit);
}

#[test]
fn test_vim_star_search_ignorecase_and_hlsearch() {
    use rdbclient::config::EditorMode;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store.clone());
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.settings.editor_mode = EditorMode::Vim;
    app.editor_mut().set_mode(EditorMode::Vim);
    app.editor_mut()
        .set_text("SELECT user_id\nFROM users\nWHERE USER_ID = 10");

    // 1. 첫 줄 'user_id' 위에 커서를 두고 '*' 입력 -> 대소문자 무시(기본 true)로 2행 'USER_ID'로 점프
    app.editor_mut().cursor_row = 0;
    app.editor_mut().cursor_col = 8; // 'user_id'
    app.handle_key(key(KeyCode::Char('*')));
    assert_eq!(app.vim_last_search, "user_id");
    assert_eq!(app.editor().cursor_row, 2);

    // '#' 로 역방향 점프 -> 0행 'user_id' 복귀
    app.handle_key(key(KeyCode::Char('#')));
    assert_eq!(app.editor().cursor_row, 0);

    // 2. hlsearch 렌더링 스모크 (COLOR_FOCUS 배경 강조)
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    let has_hl = terminal.backend().buffer().content().iter().any(|cell| {
        cell.bg == ratatui::style::Color::Yellow && cell.fg == ratatui::style::Color::Black
    });
    assert!(has_hl, "Expected hlsearch highlight on matching text");

    // 3. ':set noic' 실행 후 '*' 다시 검색 -> 대소문자 구분으로 2행 'USER_ID' 건너뛰고 0행 유지
    for ch in ":set noic".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.settings.vim_ignore_case);

    app.handle_key(key(KeyCode::Char('*')));
    assert_eq!(app.editor().cursor_row, 0);

    // 4. ':set nohls' 저장 및 재실행 후 설정 유지 확인
    for ch in ":set nohls".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.settings.vim_hlsearch);

    let app2 = App::new(store);
    assert!(!app2.settings.vim_ignore_case);
    assert!(!app2.settings.vim_hlsearch);
}

#[test]
fn test_cli_batch_mode_parse_format_and_sqlite_execution() {
    use rdbclient::cli::{
        find_profile, format_connections_list, format_query_result, parse_args, CliAction,
        OutputFormat,
    };
    use rdbclient::config::{ConnectionProfile, DatabaseKind};
    use rdbclient::db::{sqlite::SqliteDriver, DbDriver};

    let action = parse_args([
        "rdbclient".to_string(),
        "-c".to_string(),
        "local-sqlite".to_string(),
        "-q".to_string(),
        "SELECT id, name FROM users".to_string(),
        "--format".to_string(),
        "csv".to_string(),
        "--no-header".to_string(),
    ])
    .unwrap();
    assert_eq!(
        action,
        CliAction::RunQuery {
            connection: Some("local-sqlite".to_string()),
            query: Some("SELECT id, name FROM users".to_string()),
            file: None,
            format: OutputFormat::Csv,
            no_header: true,
        }
    );

    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("cli_test.db");
    std::fs::File::create(&db_path).unwrap();

    let mut p = ConnectionProfile::new_template(DatabaseKind::Sqlite);
    p.name = "local-sqlite".to_string();
    p.database = db_path.to_string_lossy().to_string();
    p.read_only = true;

    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    store.save_connections(&[p.clone()]).unwrap();
    let loaded = store.load_connections().unwrap();
    assert!(format_connections_list(&loaded).contains("local-sqlite"));
    assert_eq!(find_profile(&loaded, Some("LOCAL-SQLITE")).unwrap().id, p.id);

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let mut rw_p = p.clone();
        rw_p.read_only = false;
        let drv = SqliteDriver::connect(&rw_p).await.unwrap();
        drv.execute_query("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)")
            .await
            .unwrap();
        drv.execute_query("INSERT INTO users (id, name) VALUES (1, 'Alice'), (2, 'Bob')")
            .await
            .unwrap();

        let res = drv
            .execute_query("SELECT id, name FROM users ORDER BY id")
            .await
            .unwrap();

        let table_out = format_query_result(&res, OutputFormat::Table, false).unwrap();
        assert!(table_out.contains("id | name"));
        assert!(table_out.contains("Alice"));
        let table_no_hdr = format_query_result(&res, OutputFormat::Table, true).unwrap();
        assert!(!table_no_hdr.contains("id | name"));
        assert!(table_no_hdr.contains("Alice"));

        let csv_out = format_query_result(&res, OutputFormat::Csv, false).unwrap();
        assert_eq!(csv_out, "id,name\n1,Alice\n2,Bob\n");
        let csv_no_hdr = format_query_result(&res, OutputFormat::Csv, true).unwrap();
        assert_eq!(csv_no_hdr, "1,Alice\n2,Bob\n");

        let tsv_out = format_query_result(&res, OutputFormat::Tsv, false).unwrap();
        assert_eq!(tsv_out, "id\tname\n1\tAlice\n2\tBob\n");
        let tsv_no_hdr = format_query_result(&res, OutputFormat::Tsv, true).unwrap();
        assert_eq!(tsv_no_hdr, "1\tAlice\n2\tBob\n");

        let json_out = format_query_result(&res, OutputFormat::Json, false).unwrap();
        assert!(json_out.contains("\"name\": \"Alice\""));

        // Read-Only 연결에서 DELETE 실행 시 차단 검증
        let err = rdbclient::cli::run_cli_with_store(
            CliAction::RunQuery {
                connection: Some("local-sqlite".to_string()),
                query: Some("DELETE FROM users".to_string()),
                file: None,
                format: OutputFormat::Table,
                no_header: false,
            },
            &store,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Read-Only"));
    });
}

#[test]
fn test_updater_semver_and_update_prompt_modal() {
    use rdbclient::app::AsyncEvent;
    use rdbclient::cli::{parse_args, CliAction};
    use rdbclient::updater::{current_target_asset, is_newer_version, UpdateInfo};

    assert!(is_newer_version("v0.2.0", "0.1.0"));
    assert!(is_newer_version("0.1.1", "0.1.0"));
    assert!(!is_newer_version("v0.1.0", "0.1.0"));
    assert!(!is_newer_version("v0.0.9", "0.1.0"));
    assert!(current_target_asset().is_some());

    assert_eq!(
        parse_args(["rdbclient".to_string(), "--update".to_string()]).unwrap(),
        CliAction::Update {
            check_only: false,
            list: false,
            force: false,
            version: None,
        }
    );
    assert_eq!(
        parse_args([
            "rdbclient".to_string(),
            "update".to_string(),
            "--check".to_string(),
        ])
        .unwrap(),
        CliAction::Update {
            check_only: true,
            list: false,
            force: false,
            version: None,
        }
    );
    assert_eq!(
        parse_args([
            "rdbclient".to_string(),
            "update".to_string(),
            "-l".to_string(),
        ])
        .unwrap(),
        CliAction::Update {
            check_only: false,
            list: true,
            force: false,
            version: None,
        }
    );
    assert_eq!(
        parse_args([
            "rdbclient".to_string(),
            "update".to_string(),
            "v0.2.1".to_string(),
            "--force".to_string(),
        ])
        .unwrap(),
        CliAction::Update {
            check_only: false,
            list: false,
            force: true,
            version: Some("v0.2.1".to_string()),
        }
    );

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    let _ = app.async_tx.send(AsyncEvent::UpdateAvailable(UpdateInfo {
        version: "v9.9.9".to_string(),
        asset_name: "rdbclient-aarch64-apple-darwin.tar.gz".to_string(),
        download_url: "https://example.com/rdbclient.tar.gz".to_string(),
        checksum_url: Some("https://example.com/rdbclient.tar.gz.sha256".to_string()),
    }));
    app.process_async_events();
    assert!(matches!(app.modal, ModalState::UpdatePrompt { .. }));

    // 렌더링 스모크 테스트
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    // 'y' 선택 시 pending_update 설정 (main.rs에서 터미널 복원 후 다운로드·exec 재시작)
    app.handle_key(key(KeyCode::Char('y')));
    assert!(app.pending_update.is_some());
    assert!(matches!(app.modal, ModalState::None));

    // 다시 모달 표시 후 'n' 선택 시 업데이트 건너뛰기
    let _ = app.async_tx.send(AsyncEvent::UpdateAvailable(UpdateInfo {
        version: "v9.9.9".to_string(),
        asset_name: "rdbclient-aarch64-apple-darwin.tar.gz".to_string(),
        download_url: "https://example.com/rdbclient.tar.gz".to_string(),
        checksum_url: None,
    }));
    app.process_async_events();
    assert!(matches!(app.modal, ModalState::UpdatePrompt { .. }));
    app.handle_key(key(KeyCode::Char('n')));
    assert!(matches!(app.modal, ModalState::None));
}

#[test]
fn test_multi_statement_run_all_with_comments_and_commit() {
    use rdbclient::config::{ConnectionProfile, DatabaseKind};
    use rdbclient::db::{connect_driver, split_sql_statements};

    let script = r#"
-- 부서 (40번 기획팀은 소속 직원이 없음 -> OUTER JOIN 테스트용)
INSERT INTO departments VALUES (10, '개발;팀', '서울');
INSERT INTO departments VALUES (20, '영업팀', '부산');
/* 블록 주석 ; 무시 */
INSERT INTO departments VALUES (30, '인사팀', '서울');
INSERT INTO departments VALUES (40, '기획팀', '판교');

COMMIT;
-- 끝 주석
"#;
    let stmts = split_sql_statements(script);
    assert_eq!(stmts.len(), 5);
    assert!(stmts[0].contains("'개발;팀'"));
    assert_eq!(stmts[4].to_ascii_uppercase(), "COMMIT");

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let tmp = TempDir::new().unwrap();
        let db_path = tmp.path().join("multi_stmt.db");
        let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
        let pool = SqlitePoolOptions::new().connect(&db_url).await.unwrap();
        sqlx::query("CREATE TABLE departments (id INTEGER PRIMARY KEY, name TEXT, loc TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;

        let store = ConfigStore::with_dir(tmp.path()).unwrap();

        let mut profile = ConnectionProfile::new_template(DatabaseKind::Sqlite);
        profile.name = "multi_sqlite".to_string();
        profile.database = db_path.to_string_lossy().to_string();

        let driver = connect_driver(&profile).await.unwrap();
        driver.set_auto_commit(false).await.unwrap();

        let mut app = App::new(store);
        app.screen = Screen::Workspace;
        app.active_profile = Some(profile);
        app.driver = Some(driver.clone());
        app.editor_mut().set_text(script);

        // Alt+R / RunAll 실행
        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT));
        assert!(app.is_busy);

        // 비동기 완료 대기
        for _ in 0..50 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            app.process_async_events();
            if !app.is_busy {
                break;
            }
        }
        assert!(!app.is_busy);
        assert!(matches!(app.modal, ModalState::None), "unexpected modal: {:?}", app.modal);
        let res = app.query_result.as_ref().expect("expected QueryResult");
        assert_eq!(res.affected_rows, 4);

        let verify = driver
            .execute_query("SELECT COUNT(*) FROM departments")
            .await
            .unwrap();
        assert_eq!(verify.rows[0][0], "4");
    });
}

#[test]
#[ignore]
fn generate_demo_svg() {
    use ratatui::style::Color;
    use rdbclient::config::{ConnectionProfile, DatabaseKind, EditorMode, EnvTag};
    use rdbclient::db::{QueryResult, TableSummary};

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;
    app.focus = FocusPane::MainPanel;
    app.editor_mut().set_mode(EditorMode::Vim);

    let mut profile = ConnectionProfile::new_template(DatabaseKind::Postgres);
    profile.name = "prod-analytics".to_string();
    profile.env_tag = EnvTag::Prod;
    app.active_profile = Some(profile);

    app.schemas = vec!["public".to_string(), "analytics".to_string()];
    app.expanded_schemas.insert("public".to_string());
    app.tables_by_schema.insert(
        "public".to_string(),
        vec![
            TableSummary {
                schema: "public".to_string(),
                name: "users".to_string(),
                table_type: "TABLE".to_string(),
            },
            TableSummary {
                schema: "public".to_string(),
                name: "orders".to_string(),
                table_type: "TABLE".to_string(),
            },
            TableSummary {
                schema: "public".to_string(),
                name: "products".to_string(),
                table_type: "TABLE".to_string(),
            },
            TableSummary {
                schema: "public".to_string(),
                name: "user_sessions".to_string(),
                table_type: "VIEW".to_string(),
            },
        ],
    );
    app.rebuild_explorer_items();
    app.explorer_selected = 1;

    app.editor_mut().set_text(
        "SELECT u.id, u.name, COUNT(o.id) AS order_count, SUM(o.total) AS revenue\n\
         FROM public.users u\n\
         JOIN public.orders o ON u.id = o.user_id\n\
         GROUP BY u.id, u.name\n\
         ORDER BY revenue DESC;",
    );
    app.query_result = Some(QueryResult {
        columns: vec![
            "id".to_string(),
            "name".to_string(),
            "order_count".to_string(),
            "revenue".to_string(),
        ],
        rows: vec![
            vec!["1".into(), "Alice Kim".into(), "14".into(), "2480.50".into()],
            vec!["2".into(), "Bob Lee".into(), "9".into(), "1720.00".into()],
            vec!["3".into(), "Carol Park".into(), "7".into(), "1190.25".into()],
            vec!["4".into(), "David Choi".into(), "4".into(), "640.00".into()],
            vec!["5".into(), "Eva Jung".into(), "2".into(), "310.00".into()],
        ],
        affected_rows: 5,
        elapsed_ms: 12,
        is_select: true,
        has_more: false,
    });
    app.status_message = "Query complete: Page 1 (1..5 rows, 12ms).".to_string();

    let w = 106u16;
    let h = 28u16;
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    let buf = terminal.backend().buffer();

    fn color_hex(c: Color, default: &str) -> String {
        match c {
            Color::Reset => default.to_string(),
            Color::Black => "#161821".to_string(),
            Color::Red => "#e06c75".to_string(),
            Color::Green => "#98c379".to_string(),
            Color::Yellow => "#e5c07b".to_string(),
            Color::Blue => "#61afef".to_string(),
            Color::Magenta => "#c678dd".to_string(),
            Color::Cyan => "#56b6c2".to_string(),
            Color::Gray => "#abb2bf".to_string(),
            Color::DarkGray => "#5c6370".to_string(),
            Color::LightRed => "#ff7b86".to_string(),
            Color::LightGreen => "#b5e890".to_string(),
            Color::LightYellow => "#ffd88a".to_string(),
            Color::LightCyan => "#70d6e3".to_string(),
            Color::White => "#e6edf3".to_string(),
            Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
            _ => default.to_string(),
        }
    }

    fn esc_xml(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }

    let cw = 8.4f32;
    let ch = 17.0f32;
    let pad_x = 14.0f32;
    let pad_top = 36.0f32;
    let pad_bot = 14.0f32;
    let svg_w = pad_x * 2.0 + (w as f32) * cw;
    let svg_h = pad_top + pad_bot + (h as f32) * ch;

    let mut svg = String::new();
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{svg_w:.0}\" height=\"{svg_h:.0}\" viewBox=\"0 0 {svg_w:.0} {svg_h:.0}\">\n"
    ));
    svg.push_str("<rect width=\"100%\" height=\"100%\" rx=\"10\" fill=\"#161821\"/>\n");
    svg.push_str("<rect width=\"100%\" height=\"28\" rx=\"10\" fill=\"#21252b\"/>\n");
    svg.push_str("<circle cx=\"18\" cy=\"14\" r=\"5.5\" fill=\"#ff5f56\"/>\n");
    svg.push_str("<circle cx=\"36\" cy=\"14\" r=\"5.5\" fill=\"#ffbd2e\"/>\n");
    svg.push_str("<circle cx=\"54\" cy=\"14\" r=\"5.5\" fill=\"#27c93f\"/>\n");
    svg.push_str(&format!(
        "<text x=\"{:.1}\" y=\"18\" text-anchor=\"middle\" fill=\"#abb2bf\" font-family=\"ui-monospace, SFMono-Regular, Menlo, Consolas, monospace\" font-size=\"12\">RDBClient — prod-analytics [PROD]</text>\n",
        svg_w / 2.0
    ));

    for y in 0..h {
        let ry = pad_top + (y as f32) * ch;
        for x in 0..w {
            let cell = &buf[(x, y)];
            let bg = color_hex(cell.bg, "#161821");
            if bg != "#161821" {
                let rx = pad_x + (x as f32) * cw;
                svg.push_str(&format!(
                    "<rect x=\"{rx:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{ch:.1}\" fill=\"{bg}\"/>\n",
                    ry - 13.0,
                    cw + 0.4
                ));
            }
        }
        for x in 0..w {
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            if sym == " " || sym.is_empty() {
                continue;
            }
            let fg = color_hex(cell.fg, "#e6edf3");
            let tx = pad_x + (x as f32) * cw;
            svg.push_str(&format!(
                "<text x=\"{tx:.1}\" y=\"{ry:.1}\" fill=\"{fg}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, Consolas, monospace\" font-size=\"13.5\">{}</text>\n",
                esc_xml(sym)
            ));
        }
    }
    svg.push_str("</svg>\n");
    std::fs::write("docs/demo.svg", svg).unwrap();
}

#[test]
fn test_mouse_drag_resizes_explorer_and_editor_results_panes() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use rdbclient::app::ResizeDrag;

    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_dir(tmp.path()).unwrap();
    let mut app = App::new(store);
    app.screen = Screen::Workspace;

    let backend = TestBackend::new(100, 40);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();

    let init_exp_w = app.layout_rects.explorer.width;
    let init_ed_h = app.layout_rects.main_panel.height;
    let seam_x = app.layout_rects.explorer.right();
    let body_mid_y = app.layout_rects.workspace_body.y + 5;

    // 1. 탐색기 우측 경계선 드래그로 폭 확대 (40%)
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: seam_x,
        row: body_mid_y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.resize_drag, Some(ResizeDrag::ExplorerWidth));

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: 40,
        row: body_mid_y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.explorer_width_pct, 40);

    // 최대치 클램프(60%) 확인
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: 95,
        row: body_mid_y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.explorer_width_pct, 60);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: 40,
        row: body_mid_y,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: 40,
        row: body_mid_y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.resize_drag, None);

    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    assert!(app.layout_rects.explorer.width > init_exp_w);

    // 2. 에디터/결과 수평 경계선 드래그로 높이 조절
    let seam_y = app.layout_rects.results.y;
    let right_mid_x = app.layout_rects.right_panel.x + 10;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: right_mid_x,
        row: seam_y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.resize_drag, Some(ResizeDrag::EditorHeight));

    let target_row = app.layout_rects.right_panel.y + 26;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: right_mid_x,
        row: target_row,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.editor_height_pct > 46);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: right_mid_x,
        row: target_row,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.resize_drag, None);

    terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
    assert!(app.layout_rects.main_panel.height > init_ed_h);
}
