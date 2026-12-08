// 연결 프로파일, 에디터 설정(VIM/TEXT), 쿼리 히스토리를 파일로 저장하고 불러오는 설정 모듈

use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{AeadCore, Aes256Gcm, Nonce};
use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Ko,
    En,
}

impl Default for Language {
    fn default() -> Self {
        Self::En
    }
}

impl Language {
    pub fn toggle(self) -> Self {
        match self {
            Self::Ko => Self::En,
            Self::En => Self::Ko,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ko => "한국어 (Korean)",
            Self::En => "English",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorMode {
    Text,
    Vim,
}

impl Default for EditorMode {
    fn default() -> Self {
        Self::Text
    }
}

impl EditorMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Text => Self::Vim,
            Self::Vim => Self::Text,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::Vim => "VIM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyBinding {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyBinding {
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self { code, modifiers }
    }

    pub fn from_key_event(key: &KeyEvent) -> Option<Self> {
        let mut mods = key.modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
        let code = match key.code {
            KeyCode::Modifier(_) | KeyCode::Null => return None,
            KeyCode::Char(c) if c.is_ascii_alphabetic() => {
                if c.is_ascii_uppercase() && !mods.contains(KeyModifiers::CONTROL) && !mods.contains(KeyModifiers::ALT) {
                    mods |= KeyModifiers::SHIFT;
                }
                KeyCode::Char(c.to_ascii_lowercase())
            }
            KeyCode::Char(c) => {
                mods.remove(KeyModifiers::SHIFT);
                KeyCode::Char(c)
            }
            KeyCode::BackTab => {
                mods.remove(KeyModifiers::SHIFT);
                KeyCode::BackTab
            }
            other => other,
        };
        Some(Self { code, modifiers: mods })
    }

    pub fn matches(&self, key: &KeyEvent) -> bool {
        let Some(incoming) = Self::from_key_event(key) else {
            return false;
        };
        incoming == *self
    }

    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.modifiers.contains(KeyModifiers::CONTROL) {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers.contains(KeyModifiers::ALT) {
            parts.push("Alt".to_string());
        }
        if self.modifiers.contains(KeyModifiers::SHIFT) {
            parts.push("Shift".to_string());
        }
        let key_name = match self.code {
            KeyCode::Char(' ') => "Space".to_string(),
            KeyCode::Char(c) => c.to_ascii_uppercase().to_string(),
            KeyCode::F(n) => format!("F{n}"),
            KeyCode::Enter => "Enter".to_string(),
            KeyCode::Tab => "Tab".to_string(),
            KeyCode::BackTab => "BackTab".to_string(),
            KeyCode::Backspace => "Backspace".to_string(),
            KeyCode::Delete => "Delete".to_string(),
            KeyCode::Insert => "Insert".to_string(),
            KeyCode::Esc => "Esc".to_string(),
            KeyCode::Left => "Left".to_string(),
            KeyCode::Right => "Right".to_string(),
            KeyCode::Up => "Up".to_string(),
            KeyCode::Down => "Down".to_string(),
            KeyCode::Home => "Home".to_string(),
            KeyCode::End => "End".to_string(),
            KeyCode::PageUp => "PageUp".to_string(),
            KeyCode::PageDown => "PageDown".to_string(),
            other => format!("{other:?}"),
        };
        parts.push(key_name);
        parts.join("+")
    }

    pub fn parse(s: &str) -> Result<Self> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(anyhow!("Empty keybinding"));
        }
        let tokens: Vec<&str> = trimmed.split('+').collect();
        let mut mods = KeyModifiers::NONE;
        let key_token = tokens.last().copied().unwrap_or("");
        for &m in &tokens[..tokens.len().saturating_sub(1)] {
            match m.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods |= KeyModifiers::CONTROL,
                "alt" | "opt" | "option" | "meta" => mods |= KeyModifiers::ALT,
                "shift" => mods |= KeyModifiers::SHIFT,
                other => return Err(anyhow!("Unknown modifier: {other}")),
            }
        }
        let kt = key_token.trim();
        let code = match kt.to_ascii_lowercase().as_str() {
            "enter" | "return" => KeyCode::Enter,
            "tab" => KeyCode::Tab,
            "backtab" => KeyCode::BackTab,
            "backspace" => KeyCode::Backspace,
            "delete" | "del" => KeyCode::Delete,
            "insert" | "ins" => KeyCode::Insert,
            "esc" | "escape" => KeyCode::Esc,
            "space" => KeyCode::Char(' '),
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" | "pgup" => KeyCode::PageUp,
            "pagedown" | "pgdn" => KeyCode::PageDown,
            lower if lower.starts_with('f') && lower.len() >= 2 => {
                let n: u8 = lower[1..]
                    .parse()
                    .map_err(|_| anyhow!("Invalid function key: {kt}"))?;
                KeyCode::F(n)
            }
            _ => {
                let mut chars = kt.chars();
                let ch = chars
                    .next()
                    .ok_or_else(|| anyhow!("Missing key in keybinding: {s}"))?;
                if chars.next().is_some() {
                    return Err(anyhow!("Unknown key token: {kt}"));
                }
                if ch.is_ascii_alphabetic() {
                    KeyCode::Char(ch.to_ascii_lowercase())
                } else {
                    mods.remove(KeyModifiers::SHIFT);
                    KeyCode::Char(ch)
                }
            }
        };
        Ok(Self { code, modifiers: mods })
    }
}

impl Serialize for KeyBinding {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.display())
    }
}

impl<'de> Deserialize<'de> for KeyBinding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    RunAll,
    RunLine,
    ToggleMainTab,
    ToggleEditorMode,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    FormatSql,
    SaveQuery,
    LoadQuery,
    ClearEditor,
    History,
    SqlHelp,
    Connections,
    Settings,
    Help,
    Quit,
    CopySelection,
    FocusExplorer,
    FocusMain,
    FocusResults,
    Autocomplete,
    ToggleAutoCommit,
    CommitTx,
    RollbackTx,
    ExplainQuery,
}

impl KeyAction {
    pub const ALL: &'static [KeyAction] = &[
        KeyAction::RunAll,
        KeyAction::RunLine,
        KeyAction::ToggleMainTab,
        KeyAction::ToggleEditorMode,
        KeyAction::NewTab,
        KeyAction::CloseTab,
        KeyAction::NextTab,
        KeyAction::PrevTab,
        KeyAction::FormatSql,
        KeyAction::SaveQuery,
        KeyAction::LoadQuery,
        KeyAction::ClearEditor,
        KeyAction::History,
        KeyAction::SqlHelp,
        KeyAction::Connections,
        KeyAction::Settings,
        KeyAction::Help,
        KeyAction::Quit,
        KeyAction::CopySelection,
        KeyAction::FocusExplorer,
        KeyAction::FocusMain,
        KeyAction::FocusResults,
        KeyAction::Autocomplete,
        KeyAction::ToggleAutoCommit,
        KeyAction::CommitTx,
        KeyAction::RollbackTx,
        KeyAction::ExplainQuery,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Self::RunAll, Language::Ko) => "전체 SQL 실행",
            (Self::RunAll, Language::En) => "Run All SQL",
            (Self::RunLine, Language::Ko) => "현재 줄 SQL 실행",
            (Self::RunLine, Language::En) => "Run Current Line",
            (Self::ToggleMainTab, Language::Ko) => "에디터 ↔ 구조 탭 전환",
            (Self::ToggleMainTab, Language::En) => "Toggle Editor / Structure",
            (Self::ToggleEditorMode, Language::Ko) => "VIM ↔ TEXT 모드 전환",
            (Self::ToggleEditorMode, Language::En) => "Toggle VIM / TEXT Mode",
            (Self::NewTab, Language::Ko) => "새 SQL 탭",
            (Self::NewTab, Language::En) => "New SQL Tab",
            (Self::CloseTab, Language::Ko) => "현재 SQL 탭 닫기",
            (Self::CloseTab, Language::En) => "Close SQL Tab",
            (Self::NextTab, Language::Ko) => "다음 SQL 탭",
            (Self::NextTab, Language::En) => "Next SQL Tab",
            (Self::PrevTab, Language::Ko) => "이전 SQL 탭",
            (Self::PrevTab, Language::En) => "Previous SQL Tab",
            (Self::FormatSql, Language::Ko) => "SQL 포맷팅",
            (Self::FormatSql, Language::En) => "Format SQL",
            (Self::SaveQuery, Language::Ko) => "쿼리 저장",
            (Self::SaveQuery, Language::En) => "Save Query",
            (Self::LoadQuery, Language::Ko) => "저장된 쿼리 불러오기",
            (Self::LoadQuery, Language::En) => "Load Saved Query",
            (Self::ClearEditor, Language::Ko) => "에디터 내용 비우기",
            (Self::ClearEditor, Language::En) => "Clear Editor",
            (Self::History, Language::Ko) => "쿼리 실행 히스토리",
            (Self::History, Language::En) => "Query History",
            (Self::SqlHelp, Language::Ko) => "DB SQL 문법 도움말",
            (Self::SqlHelp, Language::En) => "DB SQL Syntax Help",
            (Self::Connections, Language::Ko) => "연결 관리자 화면",
            (Self::Connections, Language::En) => "Connection Manager",
            (Self::Settings, Language::Ko) => "환경설정 열기",
            (Self::Settings, Language::En) => "Open Settings",
            (Self::Help, Language::Ko) => "도움말 열기",
            (Self::Help, Language::En) => "Open Help",
            (Self::Quit, Language::Ko) => "프로그램 종료",
            (Self::Quit, Language::En) => "Quit Application",
            (Self::CopySelection, Language::Ko) => "선택 영역 복사",
            (Self::CopySelection, Language::En) => "Copy Selection",
            (Self::FocusExplorer, Language::Ko) => "탐색기 패널 이동",
            (Self::FocusExplorer, Language::En) => "Focus Explorer Pane",
            (Self::FocusMain, Language::Ko) => "메인 패널 이동",
            (Self::FocusMain, Language::En) => "Focus Main Pane",
            (Self::FocusResults, Language::Ko) => "결과 패널 이동",
            (Self::FocusResults, Language::En) => "Focus Results Pane",
            (Self::Autocomplete, Language::Ko) => "SQL 자동완성",
            (Self::Autocomplete, Language::En) => "SQL Autocomplete",
            (Self::ToggleAutoCommit, Language::Ko) => "Auto-Commit 전환",
            (Self::ToggleAutoCommit, Language::En) => "Toggle Auto-Commit",
            (Self::CommitTx, Language::Ko) => "트랜잭션 커밋 (COMMIT)",
            (Self::CommitTx, Language::En) => "Commit Transaction",
            (Self::RollbackTx, Language::Ko) => "트랜잭션 롤백 (ROLLBACK)",
            (Self::RollbackTx, Language::En) => "Rollback Transaction",
            (Self::ExplainQuery, Language::Ko) => "실행 계획 (EXPLAIN)",
            (Self::ExplainQuery, Language::En) => "Explain Query Plan",
        }
    }

    pub const fn default_binding(self) -> KeyBinding {
        match self {
            Self::RunAll => KeyBinding::new(KeyCode::Char('r'), KeyModifiers::ALT),
            Self::RunLine => KeyBinding::new(KeyCode::Enter, KeyModifiers::ALT),
            Self::ToggleMainTab => KeyBinding::new(KeyCode::Char('t'), KeyModifiers::ALT),
            Self::ToggleEditorMode => KeyBinding::new(KeyCode::Char('g'), KeyModifiers::ALT),
            Self::NewTab => KeyBinding::new(KeyCode::Char('n'), KeyModifiers::ALT),
            Self::CloseTab => KeyBinding::new(KeyCode::Char('w'), KeyModifiers::ALT),
            Self::NextTab => KeyBinding::new(KeyCode::Char('e'), KeyModifiers::ALT),
            Self::PrevTab => KeyBinding::new(KeyCode::Char('p'), KeyModifiers::ALT),
            Self::FormatSql => KeyBinding::new(KeyCode::Char('f'), KeyModifiers::ALT),
            Self::SaveQuery => KeyBinding::new(KeyCode::Char('s'), KeyModifiers::ALT),
            Self::LoadQuery => KeyBinding::new(KeyCode::Char('o'), KeyModifiers::ALT),
            Self::ClearEditor => KeyBinding::new(KeyCode::Char('l'), KeyModifiers::ALT),
            Self::History => KeyBinding::new(KeyCode::Char('y'), KeyModifiers::ALT),
            Self::SqlHelp => KeyBinding::new(KeyCode::Char('h'), KeyModifiers::ALT),
            Self::Connections => KeyBinding::new(KeyCode::Char('x'), KeyModifiers::ALT),
            Self::Settings => KeyBinding::new(KeyCode::Char('u'), KeyModifiers::ALT),
            Self::Help => KeyBinding::new(KeyCode::Char('k'), KeyModifiers::ALT),
            Self::Quit => KeyBinding::new(KeyCode::Char('q'), KeyModifiers::ALT),
            Self::CopySelection => KeyBinding::new(KeyCode::Char('c'), KeyModifiers::ALT),
            Self::FocusExplorer => KeyBinding::new(KeyCode::Char('1'), KeyModifiers::ALT),
            Self::FocusMain => KeyBinding::new(KeyCode::Char('2'), KeyModifiers::ALT),
            Self::FocusResults => KeyBinding::new(KeyCode::Char('3'), KeyModifiers::ALT),
            Self::Autocomplete => KeyBinding::new(KeyCode::Char(' '), KeyModifiers::CONTROL),
            Self::ToggleAutoCommit => KeyBinding::new(KeyCode::Char('a'), KeyModifiers::ALT),
            Self::CommitTx => KeyBinding::new(KeyCode::Char('m'), KeyModifiers::ALT),
            Self::RollbackTx => KeyBinding::new(KeyCode::Char('z'), KeyModifiers::ALT),
            Self::ExplainQuery => KeyBinding::new(KeyCode::Char('i'), KeyModifiers::ALT),
        }
    }
}

fn def_run_all() -> KeyBinding { KeyAction::RunAll.default_binding() }
fn def_run_line() -> KeyBinding { KeyAction::RunLine.default_binding() }
fn def_toggle_main_tab() -> KeyBinding { KeyAction::ToggleMainTab.default_binding() }
fn def_toggle_editor_mode() -> KeyBinding { KeyAction::ToggleEditorMode.default_binding() }
fn def_new_tab() -> KeyBinding { KeyAction::NewTab.default_binding() }
fn def_close_tab() -> KeyBinding { KeyAction::CloseTab.default_binding() }
fn def_next_tab() -> KeyBinding { KeyAction::NextTab.default_binding() }
fn def_prev_tab() -> KeyBinding { KeyAction::PrevTab.default_binding() }
fn def_format_sql() -> KeyBinding { KeyAction::FormatSql.default_binding() }
fn def_save_query() -> KeyBinding { KeyAction::SaveQuery.default_binding() }
fn def_load_query() -> KeyBinding { KeyAction::LoadQuery.default_binding() }
fn def_clear_editor() -> KeyBinding { KeyAction::ClearEditor.default_binding() }
fn def_history() -> KeyBinding { KeyAction::History.default_binding() }
fn def_sql_help() -> KeyBinding { KeyAction::SqlHelp.default_binding() }
fn def_connections() -> KeyBinding { KeyAction::Connections.default_binding() }
fn def_settings() -> KeyBinding { KeyAction::Settings.default_binding() }
fn def_help() -> KeyBinding { KeyAction::Help.default_binding() }
fn def_quit() -> KeyBinding { KeyAction::Quit.default_binding() }
fn def_copy_selection() -> KeyBinding { KeyAction::CopySelection.default_binding() }
fn def_focus_explorer() -> KeyBinding { KeyAction::FocusExplorer.default_binding() }
fn def_focus_main() -> KeyBinding { KeyAction::FocusMain.default_binding() }
fn def_focus_results() -> KeyBinding { KeyAction::FocusResults.default_binding() }
fn def_autocomplete() -> KeyBinding { KeyAction::Autocomplete.default_binding() }
fn def_toggle_auto_commit() -> KeyBinding { KeyAction::ToggleAutoCommit.default_binding() }
fn def_commit_tx() -> KeyBinding { KeyAction::CommitTx.default_binding() }
fn def_rollback_tx() -> KeyBinding { KeyAction::RollbackTx.default_binding() }
fn def_explain_query() -> KeyBinding { KeyAction::ExplainQuery.default_binding() }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeymapPreset {
    AntigravityRemote,
    MacOs,
    Linux,
    Windows,
    Custom,
}

impl Default for KeymapPreset {
    fn default() -> Self {
        Self::AntigravityRemote
    }
}

impl KeymapPreset {
    pub const SELECTABLE: &'static [KeymapPreset] = &[
        KeymapPreset::AntigravityRemote,
        KeymapPreset::MacOs,
        KeymapPreset::Linux,
        KeymapPreset::Windows,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Self::AntigravityRemote, Language::Ko) => "Antigravity Remote / 브라우저",
            (Self::AntigravityRemote, Language::En) => "Antigravity Remote / Browser",
            (Self::MacOs, _) => "macOS",
            (Self::Linux, _) => "Linux",
            (Self::Windows, _) => "Windows",
            (Self::Custom, Language::Ko) => "사용자 지정 (Custom)",
            (Self::Custom, Language::En) => "Custom",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::SELECTABLE.iter().position(|&p| p == self);
        match idx {
            Some(i) => Self::SELECTABLE[(i + 1) % Self::SELECTABLE.len()],
            None => Self::SELECTABLE[0],
        }
    }

    pub fn prev(self) -> Self {
        let idx = Self::SELECTABLE.iter().position(|&p| p == self);
        match idx {
            Some(i) => Self::SELECTABLE[(i + Self::SELECTABLE.len() - 1) % Self::SELECTABLE.len()],
            None => Self::SELECTABLE[Self::SELECTABLE.len() - 1],
        }
    }

    pub const fn binding_for(self, action: KeyAction) -> KeyBinding {
        match self {
            Self::AntigravityRemote | Self::Custom => action.default_binding(),
            Self::MacOs => match action {
                KeyAction::RunAll => KeyBinding::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
                KeyAction::RunLine => KeyBinding::new(KeyCode::Char('j'), KeyModifiers::CONTROL),
                KeyAction::ToggleMainTab => KeyBinding::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
                KeyAction::ToggleEditorMode => KeyBinding::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                KeyAction::NewTab => KeyBinding::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                KeyAction::CloseTab => KeyBinding::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
                KeyAction::NextTab => KeyBinding::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
                KeyAction::PrevTab => KeyBinding::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
                KeyAction::FormatSql => KeyBinding::new(KeyCode::Char('b'), KeyModifiers::CONTROL),
                KeyAction::SaveQuery => KeyBinding::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
                KeyAction::LoadQuery => KeyBinding::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
                KeyAction::ClearEditor => KeyBinding::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
                KeyAction::History => KeyBinding::new(KeyCode::Char('h'), KeyModifiers::CONTROL),
                KeyAction::SqlHelp => KeyBinding::new(KeyCode::Char('/'), KeyModifiers::CONTROL),
                KeyAction::Connections => KeyBinding::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
                KeyAction::Settings => KeyBinding::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
                KeyAction::Help => KeyBinding::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
                KeyAction::Quit => KeyBinding::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
                KeyAction::CopySelection => KeyBinding::new(KeyCode::Char('c'), KeyModifiers::ALT),
                KeyAction::FocusExplorer => KeyBinding::new(KeyCode::Char('1'), KeyModifiers::ALT),
                KeyAction::FocusMain => KeyBinding::new(KeyCode::Char('2'), KeyModifiers::ALT),
                KeyAction::FocusResults => KeyBinding::new(KeyCode::Char('3'), KeyModifiers::ALT),
                KeyAction::Autocomplete => KeyBinding::new(KeyCode::Char(' '), KeyModifiers::CONTROL),
                KeyAction::ToggleAutoCommit => KeyBinding::new(KeyCode::Char('a'), KeyModifiers::ALT),
                KeyAction::CommitTx => KeyBinding::new(KeyCode::Char('m'), KeyModifiers::ALT),
                KeyAction::RollbackTx => KeyBinding::new(KeyCode::Char('z'), KeyModifiers::ALT),
                KeyAction::ExplainQuery => KeyBinding::new(KeyCode::Char('i'), KeyModifiers::ALT),
            },
            Self::Linux => match action {
                KeyAction::RunAll => KeyBinding::new(KeyCode::F(5), KeyModifiers::NONE),
                KeyAction::RunLine => KeyBinding::new(KeyCode::F(6), KeyModifiers::NONE),
                KeyAction::ToggleMainTab => KeyBinding::new(KeyCode::F(2), KeyModifiers::NONE),
                KeyAction::ToggleEditorMode => KeyBinding::new(KeyCode::F(3), KeyModifiers::NONE),
                KeyAction::NewTab => KeyBinding::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                KeyAction::CloseTab => KeyBinding::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
                KeyAction::NextTab => KeyBinding::new(KeyCode::F(8), KeyModifiers::NONE),
                KeyAction::PrevTab => KeyBinding::new(KeyCode::Char('p'), KeyModifiers::ALT),
                KeyAction::FormatSql => KeyBinding::new(KeyCode::Char('b'), KeyModifiers::CONTROL),
                KeyAction::SaveQuery => KeyBinding::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
                KeyAction::LoadQuery => KeyBinding::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
                KeyAction::ClearEditor => KeyBinding::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
                KeyAction::History => KeyBinding::new(KeyCode::Char('h'), KeyModifiers::CONTROL),
                KeyAction::SqlHelp => KeyBinding::new(KeyCode::Char('/'), KeyModifiers::CONTROL),
                KeyAction::Connections => KeyBinding::new(KeyCode::F(9), KeyModifiers::NONE),
                KeyAction::Settings => KeyBinding::new(KeyCode::F(10), KeyModifiers::NONE),
                KeyAction::Help => KeyBinding::new(KeyCode::F(1), KeyModifiers::NONE),
                KeyAction::Quit => KeyBinding::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
                KeyAction::CopySelection => KeyBinding::new(KeyCode::Char('c'), KeyModifiers::ALT),
                KeyAction::FocusExplorer => KeyBinding::new(KeyCode::Char('1'), KeyModifiers::ALT),
                KeyAction::FocusMain => KeyBinding::new(KeyCode::Char('2'), KeyModifiers::ALT),
                KeyAction::FocusResults => KeyBinding::new(KeyCode::Char('3'), KeyModifiers::ALT),
                KeyAction::Autocomplete => KeyBinding::new(KeyCode::Char(' '), KeyModifiers::CONTROL),
                KeyAction::ToggleAutoCommit => KeyBinding::new(KeyCode::Char('a'), KeyModifiers::ALT),
                KeyAction::CommitTx => KeyBinding::new(KeyCode::Char('m'), KeyModifiers::ALT),
                KeyAction::RollbackTx => KeyBinding::new(KeyCode::Char('z'), KeyModifiers::ALT),
                KeyAction::ExplainQuery => KeyBinding::new(KeyCode::Char('i'), KeyModifiers::ALT),
            },
            Self::Windows => match action {
                KeyAction::RunAll => KeyBinding::new(KeyCode::F(5), KeyModifiers::NONE),
                KeyAction::RunLine => KeyBinding::new(KeyCode::Enter, KeyModifiers::CONTROL),
                KeyAction::ToggleMainTab => KeyBinding::new(KeyCode::F(2), KeyModifiers::NONE),
                KeyAction::ToggleEditorMode => KeyBinding::new(KeyCode::F(3), KeyModifiers::NONE),
                KeyAction::NewTab => KeyBinding::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                KeyAction::CloseTab => KeyBinding::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
                KeyAction::NextTab => KeyBinding::new(KeyCode::F(8), KeyModifiers::NONE),
                KeyAction::PrevTab => KeyBinding::new(KeyCode::Char('p'), KeyModifiers::ALT),
                KeyAction::FormatSql => KeyBinding::new(KeyCode::Char('f'), KeyModifiers::ALT),
                KeyAction::SaveQuery => KeyBinding::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
                KeyAction::LoadQuery => KeyBinding::new(KeyCode::Char('o'), KeyModifiers::CONTROL),
                KeyAction::ClearEditor => KeyBinding::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
                KeyAction::History => KeyBinding::new(KeyCode::Char('h'), KeyModifiers::CONTROL),
                KeyAction::SqlHelp => KeyBinding::new(KeyCode::Char('/'), KeyModifiers::CONTROL),
                KeyAction::Connections => KeyBinding::new(KeyCode::F(9), KeyModifiers::NONE),
                KeyAction::Settings => KeyBinding::new(KeyCode::F(10), KeyModifiers::NONE),
                KeyAction::Help => KeyBinding::new(KeyCode::F(1), KeyModifiers::NONE),
                KeyAction::Quit => KeyBinding::new(KeyCode::Char('q'), KeyModifiers::ALT),
                KeyAction::CopySelection => KeyBinding::new(KeyCode::Char('c'), KeyModifiers::ALT),
                KeyAction::FocusExplorer => KeyBinding::new(KeyCode::Char('1'), KeyModifiers::ALT),
                KeyAction::FocusMain => KeyBinding::new(KeyCode::Char('2'), KeyModifiers::ALT),
                KeyAction::FocusResults => KeyBinding::new(KeyCode::Char('3'), KeyModifiers::ALT),
                KeyAction::Autocomplete => KeyBinding::new(KeyCode::Char(' '), KeyModifiers::CONTROL),
                KeyAction::ToggleAutoCommit => KeyBinding::new(KeyCode::Char('a'), KeyModifiers::ALT),
                KeyAction::CommitTx => KeyBinding::new(KeyCode::Char('m'), KeyModifiers::ALT),
                KeyAction::RollbackTx => KeyBinding::new(KeyCode::Char('z'), KeyModifiers::ALT),
                KeyAction::ExplainQuery => KeyBinding::new(KeyCode::Char('i'), KeyModifiers::ALT),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBindings {
    #[serde(default = "def_run_all")]
    pub run_all: KeyBinding,
    #[serde(default = "def_run_line")]
    pub run_line: KeyBinding,
    #[serde(default = "def_toggle_main_tab")]
    pub toggle_main_tab: KeyBinding,
    #[serde(default = "def_toggle_editor_mode")]
    pub toggle_editor_mode: KeyBinding,
    #[serde(default = "def_new_tab")]
    pub new_tab: KeyBinding,
    #[serde(default = "def_close_tab")]
    pub close_tab: KeyBinding,
    #[serde(default = "def_next_tab")]
    pub next_tab: KeyBinding,
    #[serde(default = "def_prev_tab")]
    pub prev_tab: KeyBinding,
    #[serde(default = "def_format_sql")]
    pub format_sql: KeyBinding,
    #[serde(default = "def_save_query")]
    pub save_query: KeyBinding,
    #[serde(default = "def_load_query")]
    pub load_query: KeyBinding,
    #[serde(default = "def_clear_editor")]
    pub clear_editor: KeyBinding,
    #[serde(default = "def_history")]
    pub history: KeyBinding,
    #[serde(default = "def_sql_help")]
    pub sql_help: KeyBinding,
    #[serde(default = "def_connections")]
    pub connections: KeyBinding,
    #[serde(default = "def_settings")]
    pub settings: KeyBinding,
    #[serde(default = "def_help")]
    pub help: KeyBinding,
    #[serde(default = "def_quit")]
    pub quit: KeyBinding,
    #[serde(default = "def_copy_selection")]
    pub copy_selection: KeyBinding,
    #[serde(default = "def_focus_explorer")]
    pub focus_explorer: KeyBinding,
    #[serde(default = "def_focus_main")]
    pub focus_main: KeyBinding,
    #[serde(default = "def_focus_results")]
    pub focus_results: KeyBinding,
    #[serde(default = "def_autocomplete")]
    pub autocomplete: KeyBinding,
    #[serde(default = "def_toggle_auto_commit")]
    pub toggle_auto_commit: KeyBinding,
    #[serde(default = "def_commit_tx")]
    pub commit_tx: KeyBinding,
    #[serde(default = "def_rollback_tx")]
    pub rollback_tx: KeyBinding,
    #[serde(default = "def_explain_query")]
    pub explain_query: KeyBinding,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            run_all: KeyAction::RunAll.default_binding(),
            run_line: KeyAction::RunLine.default_binding(),
            toggle_main_tab: KeyAction::ToggleMainTab.default_binding(),
            toggle_editor_mode: KeyAction::ToggleEditorMode.default_binding(),
            new_tab: KeyAction::NewTab.default_binding(),
            close_tab: KeyAction::CloseTab.default_binding(),
            next_tab: KeyAction::NextTab.default_binding(),
            prev_tab: KeyAction::PrevTab.default_binding(),
            format_sql: KeyAction::FormatSql.default_binding(),
            save_query: KeyAction::SaveQuery.default_binding(),
            load_query: KeyAction::LoadQuery.default_binding(),
            clear_editor: KeyAction::ClearEditor.default_binding(),
            history: KeyAction::History.default_binding(),
            sql_help: KeyAction::SqlHelp.default_binding(),
            connections: KeyAction::Connections.default_binding(),
            settings: KeyAction::Settings.default_binding(),
            help: KeyAction::Help.default_binding(),
            quit: KeyAction::Quit.default_binding(),
            copy_selection: KeyAction::CopySelection.default_binding(),
            focus_explorer: KeyAction::FocusExplorer.default_binding(),
            focus_main: KeyAction::FocusMain.default_binding(),
            focus_results: KeyAction::FocusResults.default_binding(),
            autocomplete: KeyAction::Autocomplete.default_binding(),
            toggle_auto_commit: KeyAction::ToggleAutoCommit.default_binding(),
            commit_tx: KeyAction::CommitTx.default_binding(),
            rollback_tx: KeyAction::RollbackTx.default_binding(),
            explain_query: KeyAction::ExplainQuery.default_binding(),
        }
    }
}

impl KeyBindings {
    pub fn from_preset(preset: KeymapPreset) -> Self {
        Self {
            run_all: preset.binding_for(KeyAction::RunAll),
            run_line: preset.binding_for(KeyAction::RunLine),
            toggle_main_tab: preset.binding_for(KeyAction::ToggleMainTab),
            toggle_editor_mode: preset.binding_for(KeyAction::ToggleEditorMode),
            new_tab: preset.binding_for(KeyAction::NewTab),
            close_tab: preset.binding_for(KeyAction::CloseTab),
            next_tab: preset.binding_for(KeyAction::NextTab),
            prev_tab: preset.binding_for(KeyAction::PrevTab),
            format_sql: preset.binding_for(KeyAction::FormatSql),
            save_query: preset.binding_for(KeyAction::SaveQuery),
            load_query: preset.binding_for(KeyAction::LoadQuery),
            clear_editor: preset.binding_for(KeyAction::ClearEditor),
            history: preset.binding_for(KeyAction::History),
            sql_help: preset.binding_for(KeyAction::SqlHelp),
            connections: preset.binding_for(KeyAction::Connections),
            settings: preset.binding_for(KeyAction::Settings),
            help: preset.binding_for(KeyAction::Help),
            quit: preset.binding_for(KeyAction::Quit),
            copy_selection: preset.binding_for(KeyAction::CopySelection),
            focus_explorer: preset.binding_for(KeyAction::FocusExplorer),
            focus_main: preset.binding_for(KeyAction::FocusMain),
            focus_results: preset.binding_for(KeyAction::FocusResults),
            autocomplete: preset.binding_for(KeyAction::Autocomplete),
            toggle_auto_commit: preset.binding_for(KeyAction::ToggleAutoCommit),
            commit_tx: preset.binding_for(KeyAction::CommitTx),
            rollback_tx: preset.binding_for(KeyAction::RollbackTx),
            explain_query: preset.binding_for(KeyAction::ExplainQuery),
        }
    }

    pub fn get(&self, action: KeyAction) -> &KeyBinding {
        match action {
            KeyAction::RunAll => &self.run_all,
            KeyAction::RunLine => &self.run_line,
            KeyAction::ToggleMainTab => &self.toggle_main_tab,
            KeyAction::ToggleEditorMode => &self.toggle_editor_mode,
            KeyAction::NewTab => &self.new_tab,
            KeyAction::CloseTab => &self.close_tab,
            KeyAction::NextTab => &self.next_tab,
            KeyAction::PrevTab => &self.prev_tab,
            KeyAction::FormatSql => &self.format_sql,
            KeyAction::SaveQuery => &self.save_query,
            KeyAction::LoadQuery => &self.load_query,
            KeyAction::ClearEditor => &self.clear_editor,
            KeyAction::History => &self.history,
            KeyAction::SqlHelp => &self.sql_help,
            KeyAction::Connections => &self.connections,
            KeyAction::Settings => &self.settings,
            KeyAction::Help => &self.help,
            KeyAction::Quit => &self.quit,
            KeyAction::CopySelection => &self.copy_selection,
            KeyAction::FocusExplorer => &self.focus_explorer,
            KeyAction::FocusMain => &self.focus_main,
            KeyAction::FocusResults => &self.focus_results,
            KeyAction::Autocomplete => &self.autocomplete,
            KeyAction::ToggleAutoCommit => &self.toggle_auto_commit,
            KeyAction::CommitTx => &self.commit_tx,
            KeyAction::RollbackTx => &self.rollback_tx,
            KeyAction::ExplainQuery => &self.explain_query,
        }
    }

    pub fn set(&mut self, action: KeyAction, binding: KeyBinding) {
        let slot = match action {
            KeyAction::RunAll => &mut self.run_all,
            KeyAction::RunLine => &mut self.run_line,
            KeyAction::ToggleMainTab => &mut self.toggle_main_tab,
            KeyAction::ToggleEditorMode => &mut self.toggle_editor_mode,
            KeyAction::NewTab => &mut self.new_tab,
            KeyAction::CloseTab => &mut self.close_tab,
            KeyAction::NextTab => &mut self.next_tab,
            KeyAction::PrevTab => &mut self.prev_tab,
            KeyAction::FormatSql => &mut self.format_sql,
            KeyAction::SaveQuery => &mut self.save_query,
            KeyAction::LoadQuery => &mut self.load_query,
            KeyAction::ClearEditor => &mut self.clear_editor,
            KeyAction::History => &mut self.history,
            KeyAction::SqlHelp => &mut self.sql_help,
            KeyAction::Connections => &mut self.connections,
            KeyAction::Settings => &mut self.settings,
            KeyAction::Help => &mut self.help,
            KeyAction::Quit => &mut self.quit,
            KeyAction::CopySelection => &mut self.copy_selection,
            KeyAction::FocusExplorer => &mut self.focus_explorer,
            KeyAction::FocusMain => &mut self.focus_main,
            KeyAction::FocusResults => &mut self.focus_results,
            KeyAction::Autocomplete => &mut self.autocomplete,
            KeyAction::ToggleAutoCommit => &mut self.toggle_auto_commit,
            KeyAction::CommitTx => &mut self.commit_tx,
            KeyAction::RollbackTx => &mut self.rollback_tx,
            KeyAction::ExplainQuery => &mut self.explain_query,
        };
        *slot = binding;
    }

    pub fn reset(&mut self, action: KeyAction) {
        self.set(action, action.default_binding());
    }

    pub fn match_action(&self, key: &KeyEvent) -> Option<KeyAction> {
        KeyAction::ALL
            .iter()
            .copied()
            .find(|&action| self.get(action).matches(key))
    }

    pub fn find_conflict(&self, action: KeyAction, binding: &KeyBinding) -> Option<KeyAction> {
        KeyAction::ALL
            .iter()
            .copied()
            .find(|&other| other != action && self.get(other) == binding)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub language: Language,
    #[serde(default)]
    pub editor_mode: EditorMode,
    #[serde(default = "default_preview_limit")]
    pub preview_limit: usize,
    #[serde(default)]
    pub keymap_preset: KeymapPreset,
    #[serde(default)]
    pub keybindings: KeyBindings,
    #[serde(default)]
    pub autocomplete_enter: bool,
    #[serde(default = "default_true")]
    pub vim_ignore_case: bool,
    #[serde(default = "default_true")]
    pub vim_hlsearch: bool,
}

fn default_preview_limit() -> usize {
    100
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: Language::En,
            editor_mode: EditorMode::Text,
            preview_limit: default_preview_limit(),
            keymap_preset: KeymapPreset::default(),
            keybindings: KeyBindings::default(),
            autocomplete_enter: false,
            vim_ignore_case: true,
            vim_hlsearch: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseKind {
    Postgres,
    Mysql,
    Sqlite,
    Oracle,
}

impl DatabaseKind {
    pub fn all() -> &'static [DatabaseKind] {
        &[
            DatabaseKind::Postgres,
            DatabaseKind::Mysql,
            DatabaseKind::Sqlite,
            DatabaseKind::Oracle,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL / MariaDB",
            Self::Sqlite => "SQLite",
            Self::Oracle => "Oracle (Thin)",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Postgres => "PG",
            Self::Mysql => "MY",
            Self::Sqlite => "SQ",
            Self::Oracle => "OR",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::Mysql => 3306,
            Self::Sqlite => 0,
            Self::Oracle => 1521,
        }
    }

    pub fn is_file_based(self) -> bool {
        matches!(self, Self::Sqlite)
    }

    pub fn next(self) -> Self {
        let all = Self::all();
        let idx = all.iter().position(|&k| k == self).unwrap_or(0);
        all[(idx + 1) % all.len()]
    }

    pub fn prev(self) -> Self {
        let all = Self::all();
        let idx = all.iter().position(|&k| k == self).unwrap_or(0);
        all[(idx + all.len() - 1) % all.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EnvTag {
    #[default]
    None,
    Prod,
    Stg,
    Dev,
}

impl EnvTag {
    pub fn badge(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Prod => Some("PROD"),
            Self::Stg => Some("STG"),
            Self::Dev => Some("DEV"),
        }
    }

    pub fn label(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Self::None, Language::Ko) => "없음",
            (Self::None, Language::En) => "None",
            (Self::Prod, Language::Ko) => "PROD (운영)",
            (Self::Prod, Language::En) => "PROD",
            (Self::Stg, Language::Ko) => "STG (스테이징)",
            (Self::Stg, Language::En) => "STG",
            (Self::Dev, Language::Ko) => "DEV (개발)",
            (Self::Dev, Language::En) => "DEV",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::None => Self::Prod,
            Self::Prod => Self::Stg,
            Self::Stg => Self::Dev,
            Self::Dev => Self::None,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::None => Self::Dev,
            Self::Prod => Self::None,
            Self::Stg => Self::Prod,
            Self::Dev => Self::Stg,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub kind: DatabaseKind,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default = "default_true")]
    pub save_password: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub ssh_enabled: bool,
    #[serde(default)]
    pub ssh_host: String,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    #[serde(default)]
    pub ssh_user: String,
    #[serde(default)]
    pub ssh_key_path: String,
    #[serde(default)]
    pub env_tag: EnvTag,
}

fn default_true() -> bool {
    true
}

fn default_ssh_port() -> u16 {
    22
}

impl ConnectionProfile {
    pub fn new_template(kind: DatabaseKind) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            kind,
            host: if kind.is_file_based() {
                String::new()
            } else {
                "127.0.0.1".to_string()
            },
            port: kind.default_port(),
            database: String::new(),
            username: String::new(),
            password: String::new(),
            save_password: true,
            read_only: false,
            ssh_enabled: false,
            ssh_host: String::new(),
            ssh_port: 22,
            ssh_user: String::new(),
            ssh_key_path: String::new(),
            env_tag: EnvTag::None,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ConnectionsFile {
    #[serde(default)]
    connections: Vec<ConnectionProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedQuery {
    pub id: String,
    pub name: String,
    pub sql: String,
    pub updated_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SavedQueriesFile {
    #[serde(default)]
    queries: Vec<SavedQuery>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditorTabSnapshot {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditorSession {
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub tabs: Vec<EditorTabSnapshot>,
}

#[derive(Debug, Clone)]
pub struct ConfigStore {
    base_dir: PathBuf,
}

impl ConfigStore {
    pub fn default_store() -> Result<Self> {
        let base_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("rdbclient");
        Self::with_dir(base_dir)
    }

    pub fn with_dir(base_dir: impl AsRef<Path>) -> Result<Self> {
        let base_dir = base_dir.as_ref().to_path_buf();
        fs::create_dir_all(&base_dir)
            .with_context(|| format!("설정 디렉터리 생성 실패: {}", base_dir.display()))?;
        Ok(Self { base_dir })
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    fn connections_path(&self) -> PathBuf {
        self.base_dir.join("connections.toml")
    }

    fn settings_path(&self) -> PathBuf {
        self.base_dir.join("settings.toml")
    }

    fn history_path(&self) -> PathBuf {
        self.base_dir.join("query_history.txt")
    }

    fn saved_queries_path(&self) -> PathBuf {
        self.base_dir.join("saved_queries.toml")
    }

    fn editor_session_path_for(&self, profile_id: &str) -> PathBuf {
        let safe_id: String = profile_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        self.base_dir.join("sessions").join(format!("{}.toml", safe_id))
    }

    pub fn load_connections(&self) -> Result<Vec<ConnectionProfile>> {
        let path = self.connections_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("연결 설정 파일 읽기 실패: {}", path.display()))?;
        let mut parsed: ConnectionsFile = toml::from_str(&raw)
            .with_context(|| format!("연결 설정 파일 파싱 실패: {}", path.display()))?;
        let key = derive_local_key(&self.base_dir);
        for p in &mut parsed.connections {
            if !p.password.is_empty() {
                p.password = decrypt_password(&p.password, &key);
            }
        }
        Ok(parsed.connections)
    }

    pub fn save_connections(&self, profiles: &[ConnectionProfile]) -> Result<()> {
        let key = derive_local_key(&self.base_dir);
        let sanitized: Vec<ConnectionProfile> = profiles
            .iter()
            .cloned()
            .map(|mut p| {
                if !p.save_password {
                    p.password.clear();
                } else if !p.password.is_empty() {
                    if let Ok(enc) = encrypt_password(&p.password, &key) {
                        p.password = enc;
                    }
                }
                p
            })
            .collect();

        let wrapper = ConnectionsFile {
            connections: sanitized,
        };
        let content = toml::to_string_pretty(&wrapper).context("연결 설정 직렬화 실패")?;
        let path = self.connections_path();
        fs::write(&path, content)
            .with_context(|| format!("연결 설정 파일 저장 실패: {}", path.display()))?;
        set_private_permissions(&path);
        Ok(())
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        let path = self.settings_path();
        if !path.exists() {
            return Ok(AppSettings::default());
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("환경 설정 파일 읽기 실패: {}", path.display()))?;
        let parsed: AppSettings = toml::from_str(&raw)
            .with_context(|| format!("환경 설정 파일 파싱 실패: {}", path.display()))?;
        Ok(parsed)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let content = toml::to_string_pretty(settings).context("환경 설정 직렬화 실패")?;
        let path = self.settings_path();
        fs::write(&path, content)
            .with_context(|| format!("환경 설정 파일 저장 실패: {}", path.display()))?;
        Ok(())
    }

    pub fn load_history(&self) -> Result<Vec<String>> {
        let path = self.history_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("히스토리 파일 읽기 실패: {}", path.display()))?;
        let items = raw
            .split("\n---RDBCLIENT_QUERY---\n")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Ok(items)
    }

    pub fn append_history(&self, sql: &str, max_items: usize) -> Result<Vec<String>> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return self.load_history();
        }
        let mut items = self.load_history().unwrap_or_default();
        items.retain(|q| q != trimmed);
        items.insert(0, trimmed.to_string());
        items.truncate(max_items);

        let joined = items.join("\n---RDBCLIENT_QUERY---\n");
        let path = self.history_path();
        fs::write(&path, joined)
            .with_context(|| format!("히스토리 파일 저장 실패: {}", path.display()))?;
        Ok(items)
    }

    pub fn load_saved_queries(&self) -> Result<Vec<SavedQuery>> {
        let path = self.saved_queries_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("저장된 쿼리 파일 읽기 실패: {}", path.display()))?;
        let parsed: SavedQueriesFile = toml::from_str(&raw)
            .with_context(|| format!("저장된 쿼리 파일 파싱 실패: {}", path.display()))?;
        Ok(parsed.queries)
    }

    pub fn save_query(&self, name: &str, sql: &str) -> Result<Vec<SavedQuery>> {
        let trimmed_name = name.trim();
        let trimmed_sql = sql.trim();
        anyhow::ensure!(!trimmed_name.is_empty(), "쿼리 이름을 입력하세요.");
        anyhow::ensure!(!trimmed_sql.is_empty(), "저장할 SQL 내용이 비어 있습니다.");

        let mut queries = self.load_saved_queries().unwrap_or_default();
        queries.retain(|q| q.name != trimmed_name);
        queries.insert(
            0,
            SavedQuery {
                id: Uuid::new_v4().to_string(),
                name: trimmed_name.to_string(),
                sql: trimmed_sql.to_string(),
                updated_at: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
            },
        );

        let wrapper = SavedQueriesFile {
            queries: queries.clone(),
        };
        let content = toml::to_string_pretty(&wrapper).context("저장된 쿼리 직렬화 실패")?;
        let path = self.saved_queries_path();
        fs::write(&path, content)
            .with_context(|| format!("저장된 쿼리 파일 저장 실패: {}", path.display()))?;
        Ok(queries)
    }

    pub fn delete_saved_query(&self, id: &str) -> Result<Vec<SavedQuery>> {
        let mut queries = self.load_saved_queries().unwrap_or_default();
        queries.retain(|q| q.id != id);
        let wrapper = SavedQueriesFile {
            queries: queries.clone(),
        };
        let content = toml::to_string_pretty(&wrapper).context("저장된 쿼리 직렬화 실패")?;
        let path = self.saved_queries_path();
        fs::write(&path, content)
            .with_context(|| format!("저장된 쿼리 파일 저장 실패: {}", path.display()))?;
        Ok(queries)
    }

    pub fn load_editor_session_for(&self, profile_id: &str) -> Result<EditorSession> {
        let path = self.editor_session_path_for(profile_id);
        if !path.exists() {
            return Ok(EditorSession::default());
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("에디터 세션 파일 읽기 실패: {}", path.display()))?;
        let parsed: EditorSession = toml::from_str(&raw)
            .with_context(|| format!("에디터 세션 파일 파싱 실패: {}", path.display()))?;
        Ok(parsed)
    }

    pub fn save_editor_session_for(&self, profile_id: &str, session: &EditorSession) -> Result<()> {
        let content = toml::to_string_pretty(session).context("에디터 세션 직렬화 실패")?;
        let path = self.editor_session_path_for(profile_id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, content)
            .with_context(|| format!("에디터 세션 파일 저장 실패: {}", path.display()))?;
        Ok(())
    }

    pub fn delete_editor_session_for(&self, profile_id: &str) {
        let path = self.editor_session_path_for(profile_id);
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) {}

const ENC_PREFIX: &str = "enc:v1:";

fn derive_local_key(base_dir: &Path) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"rdbclient-cred-key-v1:");
    let canonical = fs::canonicalize(base_dir).unwrap_or_else(|_| base_dir.to_path_buf());
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

fn encrypt_password(plain: &str, key: &[u8; 32]) -> Result<String> {
    if plain.is_empty() || plain.starts_with(ENC_PREFIX) {
        return Ok(plain.to_string());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| anyhow!("cipher init: {e}"))?;
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ciphertext = cipher
        .encrypt(&nonce, plain.as_bytes())
        .map_err(|e| anyhow!("encrypt failed: {e}"))?;
    let mut combined = Vec::with_capacity(nonce.len() + ciphertext.len());
    combined.extend_from_slice(&nonce);
    combined.extend_from_slice(&ciphertext);
    Ok(format!("{ENC_PREFIX}{}", hex_encode(&combined)))
}

fn decrypt_password(stored: &str, key: &[u8; 32]) -> String {
    let Some(hex_str) = stored.strip_prefix(ENC_PREFIX) else {
        // 기존 평문 저장 파일과 하위 호환
        return stored.to_string();
    };
    let Some(bytes) = hex_decode(hex_str) else {
        return String::new();
    };
    if bytes.len() < 12 {
        return String::new();
    }
    let (nonce_bytes, ct) = bytes.split_at(12);
    let Ok(cipher) = Aes256Gcm::new_from_slice(key) else {
        return String::new();
    };
    let nonce = Nonce::from_slice(nonce_bytes);
    cipher
        .decrypt(nonce, ct)
        .ok()
        .and_then(|pt| String::from_utf8(pt).ok())
        .unwrap_or_default()
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16)? as u8;
        let lo = (pair[1] as char).to_digit(16)? as u8;
        out.push((hi << 4) | lo);
    }
    Some(out)
}
