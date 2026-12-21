// 애플리케이션 전역 상태, 비동기 DB 작업 처리, 하위 모듈(keys/mouse/db_ops)을 통합하는 모듈

mod db_ops;
mod keys;
mod mouse;


use crate::autocomplete::{extract_referenced_tables, suggest_completions, CompletionItem};
use crate::clipboard::copy_to_clipboard;
use crate::config::{
    AppSettings, ConfigStore, ConnectionProfile, DatabaseKind, EditorMode, EditorSession,
    EditorTabSnapshot, KeyAction, KeyBinding, KeyBindings, KeymapPreset, SavedQuery,
};
use crate::i18n::tr;
use crate::sql_help::search_sql_help;
use crate::db::{
    build_paged_query, connect_driver, is_destructive_query, is_select_like_query, ColumnInfo,
    DbDriver, QueryResult, TableDetail, TableSummary,
};
use crate::editor_state::{SqlEditorState, VimSubMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Connections,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    Explorer,
    MainPanel,
    Results,
}

impl FocusPane {
    pub fn next(self) -> Self {
        match self {
            Self::Explorer => Self::MainPanel,
            Self::MainPanel => Self::Results,
            Self::Results => Self::Explorer,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Explorer => Self::Results,
            Self::MainPanel => Self::Explorer,
            Self::Results => Self::MainPanel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Editor,
    Structure,
}

#[derive(Debug, Clone)]
pub enum ExplorerItem {
    Schema { name: String, expanded: bool },
    Table { schema: String, summary: TableSummary },
}

#[derive(Debug, Clone)]
pub struct ConnectionFormState {
    pub editing_index: Option<usize>,
    pub profile: ConnectionProfile,
    pub active_field: usize,
    pub port_buf: String,
    pub ssh_port_buf: String,
}

impl ConnectionFormState {
    pub fn new_create() -> Self {
        let profile = ConnectionProfile::new_template(DatabaseKind::Postgres);
        let port_buf = profile.port.to_string();
        let ssh_port_buf = profile.ssh_port.to_string();
        Self {
            editing_index: None,
            profile,
            active_field: 0,
            port_buf,
            ssh_port_buf,
        }
    }

    pub fn new_edit(index: usize, profile: ConnectionProfile) -> Self {
        let port_buf = if profile.port == 0 {
            String::new()
        } else {
            profile.port.to_string()
        };
        let ssh_port_buf = if profile.ssh_port == 0 {
            "22".to_string()
        } else {
            profile.ssh_port.to_string()
        };
        Self {
            editing_index: Some(index),
            profile,
            active_field: 0,
            port_buf,
            ssh_port_buf,
        }
    }

    pub fn field_count(&self) -> usize {
        if self.profile.kind.is_file_based() {
            // 0: 종류, 1: 연결 이름, 2: DB 파일 경로, 3: 읽기 전용, 4: 환경 태그
            5
        } else {
            // 0: 종류, 1: 연결 이름, 2: 호스트, 3: 포트, 4: DB/서비스명, 5: 사용자, 6: 비밀번호,
            // 7: 비밀번호 저장, 8: 읽기 전용, 9: SSH 터널 사용, 10: SSH 호스트, 11: SSH 포트, 12: SSH 사용자, 13: SSH 키 경로, 14: 환경 태그
            15
        }
    }

    pub fn next_field(&mut self) {
        let count = self.field_count();
        self.active_field = (self.active_field + 1) % count;
    }

    pub fn prev_field(&mut self) {
        let count = self.field_count();
        self.active_field = (self.active_field + count - 1) % count;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Json,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub enum FilePickerPurpose {
    SqliteConnection(ConnectionFormState),
    OpenSqlFile,
}

#[derive(Debug, Clone)]
pub struct FilePickerState {
    pub purpose: FilePickerPurpose,
    pub current_dir: PathBuf,
    pub entries: Vec<FileEntry>,
    pub selected: usize,
    pub show_hidden: bool,
}

impl FilePickerState {
    pub fn open(form: ConnectionFormState) -> Self {
        let initial = form.profile.database.trim();
        let start_dir = if !initial.is_empty() {
            let p = Path::new(initial);
            if p.is_dir() {
                p.to_path_buf()
            } else if let Some(parent) = p.parent() {
                if parent.is_dir() {
                    parent.to_path_buf()
                } else {
                    std::env::current_dir()
                        .or_else(|_| dirs::home_dir().ok_or(()))
                        .unwrap_or_else(|_| PathBuf::from("."))
                }
            } else {
                std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            }
        } else {
            std::env::current_dir()
                .or_else(|_| dirs::home_dir().ok_or(()))
                .unwrap_or_else(|_| PathBuf::from("."))
        };

        let mut state = Self {
            purpose: FilePickerPurpose::SqliteConnection(form),
            current_dir: start_dir,
            entries: Vec::new(),
            selected: 0,
            show_hidden: false,
        };
        state.reload();
        state
    }

    pub fn open_sql_file() -> Self {
        let start_dir = std::env::current_dir()
            .or_else(|_| dirs::home_dir().ok_or(()))
            .unwrap_or_else(|_| PathBuf::from("."));
        let mut state = Self {
            purpose: FilePickerPurpose::OpenSqlFile,
            current_dir: start_dir,
            entries: Vec::new(),
            selected: 0,
            show_hidden: false,
        };
        state.reload();
        state
    }

    pub fn reload(&mut self) {
        let mut dirs_list = Vec::new();
        let mut files_list = Vec::new();

        if let Ok(read_dir) = fs::read_dir(&self.current_dir) {
            for entry in read_dir.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !self.show_hidden && name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let meta = entry.metadata().ok();
                let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let item = FileEntry {
                    name,
                    path,
                    is_dir,
                    size,
                };
                if is_dir {
                    dirs_list.push(item);
                } else {
                    files_list.push(item);
                }
            }
        }

        dirs_list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files_list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        let mut entries = Vec::new();
        if let Some(parent) = self.current_dir.parent() {
            entries.push(FileEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
                size: 0,
            });
        }
        entries.extend(dirs_list);
        entries.extend(files_list);

        self.entries = entries;
        self.selected = 0;
    }
}

#[derive(Debug, Clone)]
pub enum SavePathTarget {
    Export { format: ExportFormat },
    SaveSqlFile { sql: String },
    SaveQuery { name: String },
}

#[derive(Debug, Clone)]
pub struct SavePathPickerState {
    pub return_to: SavePathTarget,
    pub current_dir: PathBuf,
    pub filename: String,
    pub entries: Vec<FileEntry>,
    pub selected: usize,
    pub show_hidden: bool,
}

impl SavePathPickerState {
    pub fn open(raw_path: &str, return_to: SavePathTarget) -> Self {
        let p = Path::new(raw_path.trim());
        let filename = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "export.sql".to_string());
        let start_dir = p
            .parent()
            .filter(|d| !d.as_os_str().is_empty() && d.is_dir())
            .map(|d| d.to_path_buf())
            .or_else(|| std::env::current_dir().ok())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));

        let mut state = Self {
            return_to,
            current_dir: start_dir,
            filename,
            entries: Vec::new(),
            selected: 0,
            show_hidden: false,
        };
        state.reload();
        state
    }

    pub fn reload(&mut self) {
        let mut dirs_list = Vec::new();
        let mut files_list = Vec::new();
        if let Ok(read_dir) = fs::read_dir(&self.current_dir) {
            for entry in read_dir.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !self.show_hidden && name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let meta = entry.metadata().ok();
                let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let item = FileEntry {
                    name,
                    path,
                    is_dir,
                    size,
                };
                if is_dir {
                    dirs_list.push(item);
                } else {
                    files_list.push(item);
                }
            }
        }
        dirs_list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files_list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        let mut entries = Vec::new();
        if let Some(parent) = self.current_dir.parent() {
            entries.push(FileEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
                size: 0,
            });
        }
        entries.extend(dirs_list);
        entries.extend(files_list);
        self.entries = entries;
        self.selected = 0;
    }

    pub fn into_modal(self, chosen_path: String) -> ModalState {
        match self.return_to {
            SavePathTarget::Export { format } => ModalState::Export {
                path: chosen_path,
                format,
            },
            SavePathTarget::SaveSqlFile { sql } => ModalState::SaveSqlFile {
                path: chosen_path,
                sql,
            },
            SavePathTarget::SaveQuery { name } => ModalState::SaveQuery {
                name,
                to_file: true,
                path: chosen_path,
            },
        }
    }
}

#[derive(Debug, Clone)]
pub enum ModalState {
    None,
    Help,
    SqlHelp {
        query: String,
        selected: usize,
        all_dbs: bool,
    },
    Settings {
        active_field: usize,
        capturing_key: bool,
    },
    ConnectionForm(ConnectionFormState),
    FilePicker(FilePickerState),
    SavePathPicker(SavePathPickerState),
    RowDetail {
        row_index: usize,
        scroll: usize,
    },
    History {
        selected: usize,
        filter: String,
        filter_active: bool,
    },
    SaveQuery {
        name: String,
        to_file: bool,
        path: String,
    },
    SaveSqlFile {
        path: String,
        sql: String,
    },
    SavedQueries { selected: usize },
    Export { path: String, format: ExportFormat },
    ConfirmDestructive { sql: String, reason: String },
    UpdatePrompt {
        version: String,
        asset_name: String,
        download_url: String,
        checksum_url: Option<String>,
    },
    Message { title: String, body: String, is_error: bool },
}

pub enum AsyncEvent {
    PingResult(Result<String, String>),
    UpdateAvailable(crate::updater::UpdateInfo),
    UpdateFinished(Result<String, String>),
    Connected {
        profile: ConnectionProfile,
        driver: Arc<dyn DbDriver>,
        schemas: Vec<String>,
        ssh_tunnel: Option<crate::ssh::SshTunnel>,
    },
    ConnectFailed(String),
    TablesLoaded {
        schema: String,
        tables: Vec<TableSummary>,
    },
    TableDetailLoaded(TableDetail),
    TableDdlLoaded {
        table: String,
        ddl: String,
    },
    AutocompleteColumnsLoaded(TableDetail),
    QueryFinished(QueryResult),
    TxFinished(String),
    DbError(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeDrag {
    ExplorerWidth,
    EditorHeight,
}

#[derive(Debug, Clone, Default)]
pub struct UiLayoutRects {
    pub workspace_body: Rect,
    pub right_panel: Rect,
    pub explorer: Rect,
    pub main_panel: Rect,
    pub editor_text: Rect,
    pub results: Rect,
    pub results_rows: Rect,
}

#[derive(Debug, Clone)]
pub struct AutocompleteState {
    pub items: Vec<CompletionItem>,
    pub selected: usize,
    pub prefix_len: usize,
}

#[derive(Debug, Clone)]
pub struct SqlEditorTab {
    pub title: String,
    pub state: SqlEditorState,
}

pub struct App {
    pub should_quit: bool,
    pub screen: Screen,
    pub config_store: ConfigStore,
    pub settings: AppSettings,
    pub profiles: Vec<ConnectionProfile>,
    pub selected_profile: usize,

    pub active_profile: Option<ConnectionProfile>,
    pub driver: Option<Arc<dyn DbDriver>>,
    pub ssh_tunnel: Option<crate::ssh::SshTunnel>,
    pub auto_commit: bool,

    pub focus: FocusPane,
    pub main_tab: MainTab,
    pub editors: Vec<SqlEditorTab>,
    pub active_editor_tab: usize,
    pub next_tab_seq: usize,
    pub history: Vec<String>,
    pub saved_queries: Vec<SavedQuery>,

    pub schemas: Vec<String>,
    pub expanded_schemas: HashSet<String>,
    pub tables_by_schema: HashMap<String, Vec<TableSummary>>,
    pub columns_by_table: HashMap<String, Vec<ColumnInfo>>,
    pub autocomplete: Option<AutocompleteState>,
    pub explorer_items: Vec<ExplorerItem>,
    pub explorer_selected: usize,
    pub explorer_filter: String,
    pub explorer_filter_active: bool,

    pub current_table_detail: Option<TableDetail>,
    pub structure_scroll: usize,

    pub query_result: Option<QueryResult>,
    pub result_row: usize,
    pub result_sel_anchor: Option<usize>,
    pub result_scroll_offset: usize,
    pub result_col_offset: usize,
    pub result_search: String,
    pub result_search_active: bool,
    pub result_sort: Option<(usize, bool)>,
    pub paged_sql_base: Option<String>,
    pub result_page: usize,
    pub result_page_size: usize,
    pub result_viewport_rows: usize,
    pub result_jump_last_row: bool,
    pub layout_rects: UiLayoutRects,
    pub explorer_width_pct: u16,
    pub editor_height_pct: u16,
    pub resize_drag: Option<ResizeDrag>,
    pub mouse_dragging: bool,
    pub mouse_capture: bool,
    pub last_copied: Option<String>,

    pub modal: ModalState,
    pub status_message: String,
    pub vim_cmdline: Option<(char, String)>,
    pub vim_last_search: String,
    pub vim_search_hidden: bool,
    pub is_busy: bool,
    pub busy_abort: Option<tokio::task::AbortHandle>,
    pub pending_update: Option<crate::updater::UpdateInfo>,

    pub async_tx: mpsc::UnboundedSender<AsyncEvent>,
    pub async_rx: mpsc::UnboundedReceiver<AsyncEvent>,
}

impl App {
    pub fn new(config_store: ConfigStore) -> Self {
        let settings = config_store.load_settings().unwrap_or_default();
        let profiles = config_store.load_connections().unwrap_or_default();
        let history = config_store.load_history().unwrap_or_default();
        let saved_queries = config_store.load_saved_queries().unwrap_or_default();
        let editors = vec![SqlEditorTab {
            title: "SQL 1".to_string(),
            state: SqlEditorState::new(settings.editor_mode),
        }];
        let active_editor_tab = 0;
        let next_tab_seq = 2;
        let result_page_size = settings.preview_limit.max(20);
        let (async_tx, async_rx) = mpsc::unbounded_channel();

        let initial_status = tr(
            settings.language,
            "연결할 데이터베이스를 선택하거나 [n]을 눌러 새 연결을 추가하세요.",
            "Select a database to connect or press [n] to add a new connection.",
        )
        .to_string();

        Self {
            should_quit: false,
            screen: Screen::Connections,
            config_store,
            settings,
            profiles,
            selected_profile: 0,
            active_profile: None,
            driver: None,
            ssh_tunnel: None,
            auto_commit: true,
            focus: FocusPane::Explorer,
            main_tab: MainTab::Editor,
            editors,
            active_editor_tab,
            next_tab_seq,
            history,
            saved_queries,
            schemas: Vec::new(),
            expanded_schemas: HashSet::new(),
            tables_by_schema: HashMap::new(),
            columns_by_table: HashMap::new(),
            autocomplete: None,
            explorer_items: Vec::new(),
            explorer_selected: 0,
            explorer_filter: String::new(),
            explorer_filter_active: false,
            current_table_detail: None,
            structure_scroll: 0,
            query_result: None,
            result_row: 0,
            result_sel_anchor: None,
            result_scroll_offset: 0,
            result_col_offset: 0,
            result_search: String::new(),
            result_search_active: false,
            result_sort: None,
            paged_sql_base: None,
            result_page: 0,
            result_page_size,
            result_viewport_rows: 15,
            result_jump_last_row: false,
            layout_rects: UiLayoutRects::default(),
            explorer_width_pct: 26,
            editor_height_pct: 46,
            resize_drag: None,
            mouse_dragging: false,
            mouse_capture: true,
            last_copied: None,
            modal: ModalState::None,
            status_message: initial_status,
            vim_cmdline: None,
            vim_last_search: String::new(),
            vim_search_hidden: false,
            is_busy: false,
            busy_abort: None,
            pending_update: None,
            async_tx,
            async_rx,
        }
    }

    pub fn editor(&self) -> &SqlEditorState {
        &self.editors[self.active_editor_tab].state
    }

    pub fn editor_mut(&mut self) -> &mut SqlEditorState {
        &mut self.editors[self.active_editor_tab].state
    }

    pub fn save_editor_session(&self) {
        let Some(profile) = &self.active_profile else {
            return;
        };
        let session = EditorSession {
            active_tab: self.active_editor_tab,
            tabs: self
                .editors
                .iter()
                .map(|t| EditorTabSnapshot {
                    title: t.title.clone(),
                    content: t.state.text(),
                })
                .collect(),
        };
        let _ = self
            .config_store
            .save_editor_session_for(&profile.id, &session);
    }

    pub fn load_editor_session_for_profile(&mut self, profile_id: &str) {
        let session = self
            .config_store
            .load_editor_session_for(profile_id)
            .unwrap_or_default();
        if session.tabs.is_empty() {
            self.editors = vec![SqlEditorTab {
                title: "SQL 1".to_string(),
                state: SqlEditorState::new(self.settings.editor_mode),
            }];
            self.active_editor_tab = 0;
            self.next_tab_seq = 2;
        } else {
            let tabs: Vec<SqlEditorTab> = session
                .tabs
                .into_iter()
                .map(|t| {
                    let mut st = SqlEditorState::new(self.settings.editor_mode);
                    if !t.content.is_empty() {
                        st.set_text(&t.content);
                    }
                    SqlEditorTab {
                        title: t.title,
                        state: st,
                    }
                })
                .collect();
            self.active_editor_tab = session.active_tab.min(tabs.len() - 1);
            self.next_tab_seq = tabs.len() + 1;
            self.editors = tabs;
        }
    }

    pub fn new_editor_tab(&mut self) {
        if self.editors.len() >= 9 {
            self.status_message = "SQL 탭은 최대 9개까지 열 수 있습니다.".to_string();
            return;
        }
        let title = format!("SQL {}", self.next_tab_seq);
        self.next_tab_seq += 1;
        self.editors.push(SqlEditorTab {
            title: title.clone(),
            state: SqlEditorState::new(self.settings.editor_mode),
        });
        self.active_editor_tab = self.editors.len() - 1;
        self.main_tab = MainTab::Editor;
        self.focus = FocusPane::MainPanel;
        self.save_editor_session();
        self.status_message = format!("새 탭 '{}'을 열었습니다.", title);
    }

    pub fn close_editor_tab(&mut self) {
        if self.editors.len() <= 1 {
            self.editor_mut().clear();
            self.save_editor_session();
            self.status_message = "마지막 탭의 내용을 비웠습니다.".to_string();
            return;
        }
        let removed = self.editors.remove(self.active_editor_tab);
        if self.active_editor_tab >= self.editors.len() {
            self.active_editor_tab = self.editors.len() - 1;
        }
        self.save_editor_session();
        self.status_message = format!("탭 '{}'을 닫았습니다.", removed.title);
    }

    pub fn next_editor_tab(&mut self) {
        if self.editors.len() > 1 {
            self.active_editor_tab = (self.active_editor_tab + 1) % self.editors.len();
            self.main_tab = MainTab::Editor;
            self.save_editor_session();
        }
    }

    pub fn prev_editor_tab(&mut self) {
        if self.editors.len() > 1 {
            self.active_editor_tab =
                (self.active_editor_tab + self.editors.len() - 1) % self.editors.len();
            self.main_tab = MainTab::Editor;
            self.save_editor_session();
        }
    }

    pub fn filtered_history(&self, filter: &str) -> Vec<&String> {
        let q = filter.trim().to_ascii_lowercase();
        if q.is_empty() {
            self.history.iter().collect()
        } else {
            self.history
                .iter()
                .filter(|h| h.to_ascii_lowercase().contains(&q))
                .collect()
        }
    }

    pub fn sort_results_by_col(&mut self, col_idx: usize) {
        let Some(res) = &mut self.query_result else {
            return;
        };
        if col_idx >= res.columns.len() {
            return;
        }
        let asc = match self.result_sort {
            Some((c, prev_asc)) if c == col_idx => !prev_asc,
            _ => true,
        };
        res.rows.sort_by(|a, b| {
            let va = a.get(col_idx).map(|s| s.as_str()).unwrap_or("");
            let vb = b.get(col_idx).map(|s| s.as_str()).unwrap_or("");
            if va == "NULL" && vb == "NULL" {
                return std::cmp::Ordering::Equal;
            }
            if va == "NULL" {
                return std::cmp::Ordering::Greater;
            }
            if vb == "NULL" {
                return std::cmp::Ordering::Less;
            }
            let ord = match (va.parse::<f64>(), vb.parse::<f64>()) {
                (Ok(na), Ok(nb)) => na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal),
                _ => va.to_ascii_lowercase().cmp(&vb.to_ascii_lowercase()),
            };
            if asc { ord } else { ord.reverse() }
        });
        self.result_sort = Some((col_idx, asc));
        self.result_row = 0;
        let dir_label = if asc { "▲" } else { "▼" };
        self.status_message = format!("'{}' 컬럼 기준 정렬 ({dir_label})", res.columns[col_idx]);
    }

    pub fn copy_current_result_cell(&mut self) {
        let Some(res) = &self.query_result else {
            return;
        };
        if res.rows.is_empty() || res.columns.is_empty() {
            return;
        }
        let r = self.result_row.min(res.rows.len() - 1);
        let c = self.result_col_offset.min(res.columns.len() - 1);
        let val = res.rows[r].get(c).cloned().unwrap_or_default();
        let col_name = &res.columns[c];
        self.last_copied = Some(val.clone());
        if copy_to_clipboard(&val) {
            self.status_message = format!("셀 '{}' 값을 클립보드에 복사했습니다.", col_name);
        } else {
            self.status_message = format!("셀 '{}' 값을 내부 버퍼에 복사했습니다.", col_name);
        }
    }

    pub fn insert_table_template(&mut self, is_update: bool) {
        let Some(ExplorerItem::Table { schema, summary }) =
            self.explorer_items.get(self.explorer_selected).cloned()
        else {
            return;
        };
        let key = format!("{schema}.{}", summary.name);
        let cols: Vec<(String, bool)> = if let Some(detail) = &self.current_table_detail {
            if detail.schema == schema && detail.table == summary.name {
                detail.columns.iter().map(|c| (c.name.clone(), c.is_pk)).collect()
            } else if let Some(cached) = self.columns_by_table.get(&key) {
                cached.iter().map(|c| (c.name.clone(), c.is_pk)).collect()
            } else {
                Vec::new()
            }
        } else if let Some(cached) = self.columns_by_table.get(&key) {
            cached.iter().map(|c| (c.name.clone(), c.is_pk)).collect()
        } else {
            Vec::new()
        };

        let table_ref = if schema.is_empty() || schema == "main" {
            summary.name.clone()
        } else {
            format!("{schema}.{}", summary.name)
        };

        let sql = if is_update {
            let set_cols: Vec<String> = if cols.is_empty() {
                vec!["col1 = ?".to_string()]
            } else {
                cols.iter()
                    .filter(|(_, pk)| !*pk)
                    .map(|(n, _)| format!("{n} = ?"))
                    .collect()
            };
            let where_col = cols
                .iter()
                .find(|(_, pk)| *pk)
                .or_else(|| cols.first())
                .map(|(n, _)| n.as_str())
                .unwrap_or("id");
            let set_part = if set_cols.is_empty() {
                format!("{where_col} = ?")
            } else {
                set_cols.join(", ")
            };
            format!("UPDATE {table_ref}\nSET {set_part}\nWHERE {where_col} = ?;\n")
        } else {
            let col_names: Vec<String> = if cols.is_empty() {
                vec!["col1".to_string(), "col2".to_string()]
            } else {
                cols.iter().map(|(n, _)| n.clone()).collect()
            };
            let placeholders: Vec<&str> = vec!["?"; col_names.len()];
            format!(
                "INSERT INTO {table_ref} ({})\nVALUES ({});\n",
                col_names.join(", "),
                placeholders.join(", ")
            )
        };

        self.editor_mut().set_text(&sql);
        self.main_tab = MainTab::Editor;
        self.focus = FocusPane::MainPanel;
        self.status_message = format!(
            "{} {} 템플릿을 에디터에 생성했습니다.",
            table_ref,
            if is_update { "UPDATE" } else { "INSERT" }
        );
    }

    pub fn cancel_busy_task(&mut self) {
        if !self.is_busy {
            return;
        }
        if let Some(handle) = self.busy_abort.take() {
            handle.abort();
        }
        self.is_busy = false;
        self.status_message = tr(
            self.settings.language,
            "실행 중인 작업을 취소했습니다.",
            "Cancelled running operation.",
        )
        .to_string();
    }

    pub fn process_async_events(&mut self) {
        while let Ok(ev) = self.async_rx.try_recv() {
            self.is_busy = false;
            self.busy_abort = None;
            match ev {
                AsyncEvent::PingResult(Ok(msg)) => {
                    self.modal = ModalState::Message {
                        title: "연결 테스트 성공".to_string(),
                        body: msg,
                        is_error: false,
                    };
                    self.status_message = "연결 테스트 성공.".to_string();
                }
                AsyncEvent::PingResult(Err(err)) => {
                    self.modal = ModalState::Message {
                        title: "연결 테스트 실패".to_string(),
                        body: err,
                        is_error: true,
                    };
                    self.status_message = "연결 테스트 실패.".to_string();
                }
                AsyncEvent::Connected {
                    profile,
                    driver,
                    schemas,
                    ssh_tunnel,
                } => {
                    self.save_editor_session();
                    self.active_profile = Some(profile.clone());
                    self.load_editor_session_for_profile(&profile.id);
                    self.driver = Some(driver.clone());
                    self.ssh_tunnel = ssh_tunnel;
                    self.auto_commit = true;
                    self.schemas = schemas.clone();
                    self.expanded_schemas.clear();
                    self.tables_by_schema.clear();
                    self.columns_by_table.clear();
                    self.autocomplete = None;
                    self.current_table_detail = None;
                    self.query_result = None;
                    self.screen = Screen::Workspace;
                    self.focus = FocusPane::Explorer;
                    self.status_message = format!(
                        "[{}] {} 접속 완료. 좌측 탐색기에서 테이블을 선택하세요.",
                        profile.kind.short_tag(),
                        profile.name
                    );

                    let preferred_schema = schemas
                        .iter()
                        .find(|s| s.eq_ignore_ascii_case(&profile.username))
                        .or_else(|| schemas.iter().find(|s| s.eq_ignore_ascii_case("public")))
                        .or_else(|| schemas.iter().find(|s| s.eq_ignore_ascii_case("main")))
                        .or_else(|| schemas.first())
                        .cloned();

                    if let Some(target_schema) = preferred_schema {
                        self.expanded_schemas.insert(target_schema.clone());
                        self.rebuild_explorer_items();
                        self.load_tables_for_schema(target_schema);
                    } else {
                        self.rebuild_explorer_items();
                    }
                }
                AsyncEvent::ConnectFailed(err) => {
                    self.modal = ModalState::Message {
                        title: "DB 접속 실패".to_string(),
                        body: err,
                        is_error: true,
                    };
                    self.status_message = "DB 접속에 실패했습니다.".to_string();
                }
                AsyncEvent::TablesLoaded { schema, tables } => {
                    self.tables_by_schema.insert(schema.clone(), tables);
                    self.expanded_schemas.insert(schema);
                    self.rebuild_explorer_items();
                }
                AsyncEvent::TableDetailLoaded(detail) => {
                    let cache_key = format!("{}.{}", detail.schema, detail.table);
                    self.columns_by_table
                        .insert(cache_key, detail.columns.clone());
                    self.status_message = format!(
                        "{}.{} 구조 조회 완료 (컬럼 {}개, 인덱스 {}개).",
                        detail.schema,
                        detail.table,
                        detail.columns.len(),
                        detail.indexes.len()
                    );
                    self.current_table_detail = Some(detail);
                    self.structure_scroll = 0;
                    self.main_tab = MainTab::Structure;
                }
                AsyncEvent::TableDdlLoaded { table, ddl } => {
                    self.modal = ModalState::SaveSqlFile {
                        path: format!("{}_ddl.sql", sanitize_filename(&table)),
                        sql: ddl,
                    };
                }
                AsyncEvent::AutocompleteColumnsLoaded(detail) => {
                    let cache_key = format!("{}.{}", detail.schema, detail.table);
                    self.columns_by_table.insert(cache_key, detail.columns);
                    if self.autocomplete.is_some()
                        || (self.focus == FocusPane::MainPanel
                            && self.main_tab == MainTab::Editor
                            && self.editor().text_before_cursor().ends_with('.'))
                    {
                        self.refresh_autocomplete();
                    }
                }
                AsyncEvent::QueryFinished(res) => {
                    self.result_sort = None;
                    if res.is_select {
                        let start_idx = self.result_page * self.result_page_size + 1;
                        let end_idx = self.result_page * self.result_page_size + res.rows.len();
                        if self.paged_sql_base.is_some() && !res.rows.is_empty() {
                            let more_hint = if res.has_more {
                                " · 다음 페이지 있음(]/PgDn)"
                            } else {
                                " · 마지막 페이지"
                            };
                            self.status_message = format!(
                                "조회 완료: Page {} ({}~{}건{}, {}ms).",
                                self.result_page + 1,
                                start_idx,
                                end_idx,
                                more_hint,
                                res.elapsed_ms
                            );
                        } else {
                            self.status_message = format!(
                                "조회 완료: {}건 ({}ms).",
                                res.rows.len(),
                                res.elapsed_ms
                            );
                        }
                    } else {
                        self.status_message = format!(
                            "실행 완료: 영향 받은 행 {}건 ({}ms).",
                            res.affected_rows, res.elapsed_ms
                        );
                    }
                    self.result_row = if self.result_jump_last_row && !res.rows.is_empty() {
                        res.rows.len() - 1
                    } else {
                        0
                    };
                    self.result_jump_last_row = false;
                    self.result_sel_anchor = None;
                    self.result_scroll_offset = 0;
                    self.result_col_offset = 0;
                    self.query_result = Some(res);
                }
                AsyncEvent::TxFinished(msg) => {
                    self.status_message = msg;
                }
                AsyncEvent::DbError(err) => {
                    self.modal = ModalState::Message {
                        title: "작업 오류".to_string(),
                        body: err,
                        is_error: true,
                    };
                    self.status_message = "오류가 발생했습니다.".to_string();
                }
                AsyncEvent::UpdateAvailable(info) => {
                    if matches!(self.modal, ModalState::None) && !self.is_busy {
                        self.modal = ModalState::UpdatePrompt {
                            version: info.version,
                            asset_name: info.asset_name,
                            download_url: info.download_url,
                            checksum_url: info.checksum_url,
                        };
                    }
                }
                AsyncEvent::UpdateFinished(res) => match res {
                    Ok(ver) => {
                        let msg = tr(
                            self.settings.language,
                            "업데이트가 완료되었습니다. 새 버전을 적용하려면 프로그램을 재시작하세요.",
                            "Update installed successfully. Please restart RDBClient to use the new version.",
                        );
                        self.modal = ModalState::Message {
                            title: format!("Update Complete ({ver})"),
                            body: msg.to_string(),
                            is_error: false,
                        };
                        self.status_message = format!("Updated to {ver}. Restart to apply.");
                    }
                    Err(e) => {
                        self.modal = ModalState::Message {
                            title: tr(self.settings.language, "업데이트 실패", "Update Failed")
                                .to_string(),
                            body: e,
                            is_error: true,
                        };
                        self.status_message =
                            tr(self.settings.language, "업데이트 실패.", "Update failed.")
                                .to_string();
                    }
                },
            }
        }
    }

    pub fn rebuild_explorer_items(&mut self) {
        let filter = self.explorer_filter.trim().to_ascii_lowercase();
        let mut items = Vec::new();
        for schema in &self.schemas {
            let expanded = self.expanded_schemas.contains(schema) || !filter.is_empty();
            let matching_tables: Vec<&TableSummary> = self
                .tables_by_schema
                .get(schema)
                .map(|tables| {
                    tables
                        .iter()
                        .filter(|t| filter.is_empty() || t.name.to_ascii_lowercase().contains(&filter))
                        .collect()
                })
                .unwrap_or_default();

            if !filter.is_empty()
                && matching_tables.is_empty()
                && !schema.to_ascii_lowercase().contains(&filter)
            {
                continue;
            }

            items.push(ExplorerItem::Schema {
                name: schema.clone(),
                expanded,
            });
            if expanded {
                for t in matching_tables {
                    items.push(ExplorerItem::Table {
                        schema: schema.clone(),
                        summary: t.clone(),
                    });
                }
            }
        }
        self.explorer_items = items;
        if self.explorer_selected >= self.explorer_items.len() {
            self.explorer_selected = self.explorer_items.len().saturating_sub(1);
        }
    }

}

impl Drop for App {
    fn drop(&mut self) {
        self.save_editor_session();
    }
}

fn rect_contains(r: Rect, col: u16, row: u16) -> bool {
    r.width > 0
        && r.height > 0
        && col >= r.x
        && col < r.x.saturating_add(r.width)
        && row >= r.y
        && row < r.y.saturating_add(r.height)
}

fn sanitize_filename(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "query".to_string()
    } else {
        s
    }
}

fn write_sql_to_file(raw_path: &str, sql: &str) -> anyhow::Result<PathBuf> {
    let trimmed = raw_path.trim();
    anyhow::ensure!(!trimmed.is_empty(), "파일 경로를 입력하세요.");
    let path = if let Some(rest) = trimmed.strip_prefix("~/") {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(&path, sql)?;
    Ok(path)
}

fn apply_input_key(buf: &mut String, key: KeyEvent) {
    match key.code {
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => buf.push(c),
        KeyCode::Backspace => {
            buf.pop();
        }
        _ => {}
    }
}

fn export_csv(path: &str, res: &QueryResult) -> anyhow::Result<()> {
    let mut wtr = csv::Writer::from_path(path)?;
    wtr.write_record(&res.columns)?;
    for row in &res.rows {
        wtr.write_record(row)?;
    }
    wtr.flush()?;
    Ok(())
}

fn export_json(path: &str, res: &QueryResult) -> anyhow::Result<()> {
    let mut objects = Vec::with_capacity(res.rows.len());
    for row in &res.rows {
        let mut map = serde_json::Map::new();
        for (i, col) in res.columns.iter().enumerate() {
            let val = row.get(i).cloned().unwrap_or_default();
            map.insert(col.clone(), serde_json::Value::String(val));
        }
        objects.push(serde_json::Value::Object(map));
    }
    let json = serde_json::to_string_pretty(&objects)?;
    fs::write(path, json)?;
    Ok(())
}
