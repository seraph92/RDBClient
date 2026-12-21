// 키보드 입력 라우팅과 모달·탐색기·결과 그리드 키 처리를 담당하는 모듈

use super::*;

impl App {
    pub fn handle_key(&mut self, key: KeyEvent) {
        if self.is_busy
            && matches!(self.modal, ModalState::None)
            && (key.code == KeyCode::Esc
                || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)))
        {
            self.cancel_busy_task();
            return;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.screen == Screen::Workspace
                && self.focus == FocusPane::MainPanel
                && self.main_tab == MainTab::Editor
                && self.editor().selected_text().is_some()
            {
                self.copy_editor_selection();
                return;
            }
            if self.screen == Screen::Workspace
                && self.focus == FocusPane::Results
                && self.result_sel_anchor.is_some()
            {
                self.copy_selected_result_rows();
                return;
            }
            self.should_quit = true;
            return;
        }
        if key.code == KeyCode::Char('q') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.should_quit = true;
            return;
        }
        if key.code == KeyCode::F(12) {
            let capturing = matches!(
                self.modal,
                ModalState::Settings {
                    capturing_key: true,
                    ..
                }
            );
            if !capturing {
                self.mouse_capture = !self.mouse_capture;
                self.mouse_dragging = false;
                self.resize_drag = None;
                self.status_message = if self.mouse_capture {
                    tr(
                        self.settings.language,
                        "마우스 모드: 앱 제어 (패널 클릭·스크롤·드래그 복사) [F12 전환]",
                        "Mouse mode: App capture (click/scroll/drag-copy) [F12 toggle]",
                    )
                    .to_string()
                } else {
                    tr(
                        self.settings.language,
                        "마우스 모드: 터미널 선택 (드래그 후 Cmd+C / 우클릭 복사 가능) [F12 복귀]",
                        "Mouse mode: Terminal native select (Cmd+C / Right-click Copy) [F12 toggle]",
                    )
                    .to_string()
                };
                return;
            }
        }

        if !matches!(self.modal, ModalState::None) {
            self.handle_modal_key(key);
            return;
        }

        match self.screen {
            Screen::Connections => self.handle_connections_key(key),
            Screen::Workspace => self.handle_workspace_key(key),
        }
    }

    pub(super) fn handle_modal_key(&mut self, key: KeyEvent) {
        let current = std::mem::replace(&mut self.modal, ModalState::None);
        match current {
            ModalState::None => {}
            ModalState::Help => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::F(1) | KeyCode::Char('q') => {}
                KeyCode::Tab => {
                    self.modal = ModalState::SqlHelp {
                        query: String::new(),
                        selected: 0,
                        all_dbs: false,
                    };
                }
                _ => self.modal = ModalState::Help,
            },
            ModalState::SqlHelp {
                mut query,
                mut selected,
                mut all_dbs,
            } => {
                let current_db = self.active_profile.as_ref().map(|p| p.kind);
                match key.code {
                    KeyCode::Esc => {}
                    KeyCode::Tab => {
                        all_dbs = !all_dbs;
                        selected = 0;
                        self.modal = ModalState::SqlHelp {
                            query,
                            selected,
                            all_dbs,
                        };
                    }
                    KeyCode::Up => {
                        selected = selected.saturating_sub(1);
                        self.modal = ModalState::SqlHelp {
                            query,
                            selected,
                            all_dbs,
                        };
                    }
                    KeyCode::Down => {
                        let count = search_sql_help(current_db, all_dbs, &query).len();
                        if selected + 1 < count {
                            selected += 1;
                        }
                        self.modal = ModalState::SqlHelp {
                            query,
                            selected,
                            all_dbs,
                        };
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        selected = 0;
                        self.modal = ModalState::SqlHelp {
                            query,
                            selected,
                            all_dbs,
                        };
                    }
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        query.push(c);
                        selected = 0;
                        self.modal = ModalState::SqlHelp {
                            query,
                            selected,
                            all_dbs,
                        };
                    }
                    KeyCode::Enter => {
                        let matches = search_sql_help(current_db, all_dbs, &query);
                        if let Some(entry) = matches.get(selected) {
                            self.editor_mut().set_text(entry.example);
                            self.main_tab = MainTab::Editor;
                            self.focus = FocusPane::MainPanel;
                            self.save_editor_session();
                            self.status_message = format!(
                                "[{}] {} {}",
                                entry.db_tag(),
                                entry.keyword,
                                tr(
                                    self.settings.language,
                                    "예제를 에디터에 삽입했습니다.",
                                    "example inserted into editor.",
                                )
                            );
                        }
                    }
                    _ => {
                        self.modal = ModalState::SqlHelp {
                            query,
                            selected,
                            all_dbs,
                        };
                    }
                }
            }
            ModalState::Settings {
                mut active_field,
                mut capturing_key,
            } => {
                let total_fields = 5 + KeyAction::ALL.len() + 3;
                let reset_field = 5 + KeyAction::ALL.len();
                let ic_field = reset_field + 1;
                let hls_field = reset_field + 2;

                if capturing_key {
                    if key.code == KeyCode::Esc {
                        capturing_key = false;
                        self.modal = ModalState::Settings {
                            active_field,
                            capturing_key,
                        };
                        return;
                    }
                    if let Some(binding) = KeyBinding::from_key_event(&key) {
                        if let Some(&action) = KeyAction::ALL.get(active_field.saturating_sub(5)) {
                            let conflict = self.settings.keybindings.find_conflict(action, &binding);
                            self.settings.keybindings.set(action, binding);
                            self.settings.keymap_preset = KeymapPreset::Custom;
                            let _ = self.config_store.save_settings(&self.settings);
                            self.status_message = if let Some(other) = conflict {
                                match self.settings.language {
                                    crate::config::Language::Ko => format!(
                                        "'{}' 단축키를 [{}]로 변경 (주의: '{}'와 중복)",
                                        action.label(self.settings.language),
                                        binding.display(),
                                        other.label(self.settings.language)
                                    ),
                                    crate::config::Language::En => format!(
                                        "Bound '{}' to [{}] (warning: conflicts with '{}')",
                                        action.label(self.settings.language),
                                        binding.display(),
                                        other.label(self.settings.language)
                                    ),
                                }
                            } else {
                                match self.settings.language {
                                    crate::config::Language::Ko => format!(
                                        "'{}' 단축키를 [{}]로 변경했습니다.",
                                        action.label(self.settings.language),
                                        binding.display()
                                    ),
                                    crate::config::Language::En => format!(
                                        "Bound '{}' to [{}].",
                                        action.label(self.settings.language),
                                        binding.display()
                                    ),
                                }
                            };
                        }
                        capturing_key = false;
                    }
                    self.modal = ModalState::Settings {
                        active_field,
                        capturing_key,
                    };
                    return;
                }

                match key.code {
                    KeyCode::Esc => {
                        let _ = self.config_store.save_settings(&self.settings);
                        self.status_message = tr(
                            self.settings.language,
                            "환경설정을 저장했습니다.",
                            "Settings saved.",
                        )
                        .to_string();
                        return;
                    }
                    KeyCode::Enter => {
                        if active_field < 5 {
                            let _ = self.config_store.save_settings(&self.settings);
                            self.status_message = tr(
                                self.settings.language,
                                "환경설정을 저장했습니다.",
                                "Settings saved.",
                            )
                            .to_string();
                            return;
                        } else if active_field == reset_field {
                            self.settings.keymap_preset = KeymapPreset::AntigravityRemote;
                            self.settings.keybindings = KeyBindings::default();
                            let _ = self.config_store.save_settings(&self.settings);
                            self.status_message = tr(
                                self.settings.language,
                                "단축키를 기본값(Antigravity Remote)으로 초기화했습니다.",
                                "Shortcuts reset to default (Antigravity Remote).",
                            )
                            .to_string();
                        } else {
                            capturing_key = true;
                        }
                    }
                    KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k') => {
                        active_field = (active_field + total_fields - 1) % total_fields;
                    }
                    KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => {
                        active_field = (active_field + 1) % total_fields;
                    }
                    KeyCode::Backspace | KeyCode::Delete if active_field >= 5 && active_field < reset_field => {
                        if let Some(&action) = KeyAction::ALL.get(active_field - 5) {
                            let preset_binding = self.settings.keymap_preset.binding_for(action);
                            self.settings.keybindings.set(action, preset_binding);
                            let _ = self.config_store.save_settings(&self.settings);
                            self.status_message = tr(
                                self.settings.language,
                                "선택한 단축키를 기본값으로 복원했습니다.",
                                "Restored selected shortcut to default.",
                            )
                            .to_string();
                        }
                    }
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') => {
                        let forward = key.code != KeyCode::Left;
                        match active_field {
                            0 => {
                                self.settings.language = self.settings.language.toggle();
                            }
                            1 => {
                                self.settings.editor_mode = self.settings.editor_mode.toggle();
                                let mode = self.settings.editor_mode;
                                for tab in &mut self.editors {
                                    tab.state.set_mode(mode);
                                }
                            }
                            2 => {
                                const SIZES: [usize; 4] = [50, 100, 200, 500];
                                let idx = SIZES
                                    .iter()
                                    .position(|&s| s == self.settings.preview_limit)
                                    .unwrap_or(1);
                                let next_idx = if forward {
                                    (idx + 1) % SIZES.len()
                                } else {
                                    (idx + SIZES.len() - 1) % SIZES.len()
                                };
                                self.settings.preview_limit = SIZES[next_idx];
                                self.result_page_size = SIZES[next_idx];
                            }
                            3 => {
                                let next_preset = if forward {
                                    self.settings.keymap_preset.next()
                                } else {
                                    self.settings.keymap_preset.prev()
                                };
                                self.settings.keymap_preset = next_preset;
                                self.settings.keybindings = KeyBindings::from_preset(next_preset);
                                self.status_message = match self.settings.language {
                                    crate::config::Language::Ko => format!(
                                        "단축키 프리셋을 '{}'로 적용했습니다.",
                                        next_preset.label(self.settings.language)
                                    ),
                                    crate::config::Language::En => format!(
                                        "Applied '{}' keymap preset.",
                                        next_preset.label(self.settings.language)
                                    ),
                                };
                            }
                            4 => {
                                self.settings.autocomplete_enter = !self.settings.autocomplete_enter;
                            }
                            f if f == ic_field => {
                                self.settings.vim_ignore_case = !self.settings.vim_ignore_case;
                            }
                            f if f == hls_field => {
                                self.settings.vim_hlsearch = !self.settings.vim_hlsearch;
                            }
                            f if f == reset_field && key.code == KeyCode::Char(' ') => {
                                self.settings.keymap_preset = KeymapPreset::AntigravityRemote;
                                self.settings.keybindings = KeyBindings::default();
                                self.status_message = tr(
                                    self.settings.language,
                                    "단축키를 기본값(Antigravity Remote)으로 초기화했습니다.",
                                    "Shortcuts reset to default (Antigravity Remote).",
                                )
                                .to_string();
                            }
                            f if f >= 5 && f < reset_field && key.code == KeyCode::Char(' ') => {
                                capturing_key = true;
                            }
                            _ => {}
                        }
                        let _ = self.config_store.save_settings(&self.settings);
                    }
                    _ => {}
                }
                self.modal = ModalState::Settings {
                    active_field,
                    capturing_key,
                };
            }
            ModalState::Message {
                title,
                body,
                is_error,
            } => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ') => {}
                _ => {
                    self.modal = ModalState::Message {
                        title,
                        body,
                        is_error,
                    };
                }
            },
            ModalState::ConfirmDestructive { sql, reason } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.execute_sql_now(&sql);
                }
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.status_message = "쿼리 실행을 취소했습니다.".to_string();
                }
                _ => {
                    self.modal = ModalState::ConfirmDestructive { sql, reason };
                }
            },
            ModalState::UpdatePrompt {
                version,
                asset_name,
                download_url,
                checksum_url,
            } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.pending_update = Some(crate::updater::UpdateInfo {
                        version,
                        asset_name,
                        download_url,
                        checksum_url,
                    });
                }
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.status_message = match self.settings.language {
                        crate::config::Language::Ko => {
                            format!("업데이트({})를 건너뛰었습니다.", version)
                        }
                        crate::config::Language::En => {
                            format!("Skipped update ({}).", version)
                        }
                    };
                }
                _ => {
                    self.modal = ModalState::UpdatePrompt {
                        version,
                        asset_name,
                        download_url,
                        checksum_url,
                    };
                }
            },
            ModalState::History {
                mut selected,
                mut filter,
                mut filter_active,
            } => {
                if filter_active {
                    match key.code {
                        KeyCode::Esc => {
                            filter.clear();
                            filter_active = false;
                            selected = 0;
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                        KeyCode::Enter => {
                            filter_active = false;
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                        KeyCode::Backspace => {
                            filter.pop();
                            selected = 0;
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                            filter.push(c);
                            selected = 0;
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                        _ => {
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                    }
                } else {
                    let count = self.filtered_history(&filter).len();
                    match key.code {
                        KeyCode::Esc => {
                            if !filter.is_empty() {
                                filter.clear();
                                selected = 0;
                                self.modal = ModalState::History {
                                    selected,
                                    filter,
                                    filter_active,
                                };
                            }
                        }
                        KeyCode::Char('/') => {
                            filter_active = true;
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            selected = selected.saturating_sub(1);
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            if selected + 1 < count {
                                selected += 1;
                            }
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                        KeyCode::Enter => {
                            if let Some(sql) = self.filtered_history(&filter).get(selected).map(|s| (*s).clone()) {
                                self.editor_mut().set_text(&sql);
                                self.main_tab = MainTab::Editor;
                                self.focus = FocusPane::MainPanel;
                                self.status_message = "히스토리에서 쿼리를 불러왔습니다.".to_string();
                            }
                        }
                        _ => {
                            self.modal = ModalState::History {
                                selected,
                                filter,
                                filter_active,
                            };
                        }
                    }
                }
            },
            ModalState::SaveQuery {
                mut name,
                mut to_file,
                mut path,
            } => {
                if to_file
                    && (key.code == KeyCode::F(4)
                        || (matches!(key.code, KeyCode::Char('o'))
                            && (key.modifiers.contains(KeyModifiers::CONTROL)
                                || key.modifiers.contains(KeyModifiers::ALT))))
                {
                    self.modal = ModalState::SavePathPicker(SavePathPickerState::open(
                        &path,
                        SavePathTarget::SaveQuery { name },
                    ));
                    return;
                }
                match key.code {
                KeyCode::Esc => {}
                KeyCode::Tab => {
                    to_file = !to_file;
                    if to_file && path.trim().is_empty() {
                        let base = name.trim();
                        path = if base.is_empty() {
                            "query.sql".to_string()
                        } else {
                            format!("{}.sql", sanitize_filename(base))
                        };
                    }
                    self.modal = ModalState::SaveQuery {
                        name,
                        to_file,
                        path,
                    };
                }
                KeyCode::Backspace => {
                    if to_file {
                        path.pop();
                    } else {
                        name.pop();
                    }
                    self.modal = ModalState::SaveQuery {
                        name,
                        to_file,
                        path,
                    };
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if to_file {
                        path.push(c);
                    } else {
                        name.push(c);
                    }
                    self.modal = ModalState::SaveQuery {
                        name,
                        to_file,
                        path,
                    };
                }
                KeyCode::Enter => {
                    let sql = self.editor().text();
                    if to_file {
                        self.save_sql_file_with_feedback(&path, &sql);
                    } else {
                        match self.config_store.save_query(&name, &sql) {
                            Ok(updated) => {
                                self.saved_queries = updated;
                                self.status_message = format!(
                                    "쿼리를 '{}' 이름으로 저장했습니다.",
                                    name.trim()
                                );
                            }
                            Err(e) => {
                                self.modal = ModalState::Message {
                                    title: tr(
                                        self.settings.language,
                                        "쿼리 저장 실패",
                                        "Save Query Failed",
                                    )
                                    .to_string(),
                                    body: format!("{:#}", e),
                                    is_error: true,
                                };
                            }
                        }
                    }
                }
                    _ => {
                        self.modal = ModalState::SaveQuery {
                            name,
                            to_file,
                            path,
                        };
                    }
                }
            }
            ModalState::SaveSqlFile { mut path, sql } => {
                if key.code == KeyCode::F(4)
                    || (matches!(key.code, KeyCode::Char('o'))
                        && (key.modifiers.contains(KeyModifiers::CONTROL)
                            || key.modifiers.contains(KeyModifiers::ALT)))
                {
                    self.modal = ModalState::SavePathPicker(SavePathPickerState::open(
                        &path,
                        SavePathTarget::SaveSqlFile { sql },
                    ));
                    return;
                }
                match key.code {
                    KeyCode::Esc => {}
                    KeyCode::Backspace => {
                        path.pop();
                        self.modal = ModalState::SaveSqlFile { path, sql };
                    }
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        path.push(c);
                        self.modal = ModalState::SaveSqlFile { path, sql };
                    }
                    KeyCode::Enter => {
                        self.save_sql_file_with_feedback(&path, &sql);
                    }
                    _ => {
                        self.modal = ModalState::SaveSqlFile { path, sql };
                    }
                }
            }
            ModalState::SavedQueries { mut selected } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Up | KeyCode::Char('k') => {
                    selected = selected.saturating_sub(1);
                    self.modal = ModalState::SavedQueries { selected };
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if selected + 1 < self.saved_queries.len() {
                        selected += 1;
                    }
                    self.modal = ModalState::SavedQueries { selected };
                }
                KeyCode::Char('s') => {
                    if let Some(q) = self.saved_queries.get(selected).cloned() {
                        let default_path = format!("{}.sql", sanitize_filename(&q.name));
                        self.modal = ModalState::SaveSqlFile {
                            path: default_path,
                            sql: q.sql,
                        };
                    } else {
                        self.modal = ModalState::SavedQueries { selected };
                    }
                }
                KeyCode::Char('o') => {
                    self.modal = ModalState::FilePicker(FilePickerState::open_sql_file());
                }
                KeyCode::Char('d') => {
                    if let Some(q) = self.saved_queries.get(selected).cloned() {
                        if let Ok(updated) = self.config_store.delete_saved_query(&q.id) {
                            self.saved_queries = updated;
                            if selected >= self.saved_queries.len() {
                                selected = self.saved_queries.len().saturating_sub(1);
                            }
                            self.status_message = format!("저장된 쿼리 '{}' 삭제 완료.", q.name);
                        }
                    }
                    self.modal = ModalState::SavedQueries { selected };
                }
                KeyCode::Enter => {
                    if let Some(q) = self.saved_queries.get(selected).cloned() {
                        self.editor_mut().set_text(&q.sql);
                        self.main_tab = MainTab::Editor;
                        self.focus = FocusPane::MainPanel;
                        self.status_message = format!("저장된 쿼리 '{}'를 불러왔습니다.", q.name);
                    }
                }
                _ => {
                    self.modal = ModalState::SavedQueries { selected };
                }
            },
            ModalState::Export {
                mut path,
                mut format,
            } => {
                if key.code == KeyCode::F(4)
                    || (matches!(key.code, KeyCode::Char('o'))
                        && (key.modifiers.contains(KeyModifiers::CONTROL)
                            || key.modifiers.contains(KeyModifiers::ALT)))
                {
                    self.modal = ModalState::SavePathPicker(SavePathPickerState::open(
                        &path,
                        SavePathTarget::Export { format },
                    ));
                    return;
                }
                match key.code {
                    KeyCode::Esc => {}
                    KeyCode::Tab => {
                        format = match format {
                            ExportFormat::Csv => {
                                if path.ends_with(".csv") {
                                    path = path.trim_end_matches(".csv").to_string() + ".json";
                                }
                                ExportFormat::Json
                            }
                            ExportFormat::Json => {
                                if path.ends_with(".json") {
                                    path = path.trim_end_matches(".json").to_string() + ".csv";
                                }
                                ExportFormat::Csv
                            }
                        };
                        self.modal = ModalState::Export { path, format };
                    }
                    KeyCode::Backspace => {
                        path.pop();
                        self.modal = ModalState::Export { path, format };
                    }
                    KeyCode::Char(c) => {
                        path.push(c);
                        self.modal = ModalState::Export { path, format };
                    }
                    KeyCode::Enter => {
                        self.export_results(&path, format);
                    }
                    _ => {
                        self.modal = ModalState::Export { path, format };
                    }
                }
            }
            ModalState::SavePathPicker(mut picker) => {
                match key.code {
                    KeyCode::Esc => {
                        let full = picker.current_dir.join(&picker.filename);
                        self.modal = picker.into_modal(full.to_string_lossy().to_string());
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        picker.selected = picker.selected.saturating_sub(1);
                        self.modal = ModalState::SavePathPicker(picker);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if picker.selected + 1 < picker.entries.len() {
                            picker.selected += 1;
                        }
                        self.modal = ModalState::SavePathPicker(picker);
                    }
                    KeyCode::Backspace | KeyCode::Left => {
                        if let Some(parent) = picker.current_dir.parent() {
                            picker.current_dir = parent.to_path_buf();
                            picker.reload();
                        }
                        self.modal = ModalState::SavePathPicker(picker);
                    }
                    KeyCode::Char('~') => {
                        if let Some(home) = dirs::home_dir() {
                            picker.current_dir = home;
                            picker.reload();
                        }
                        self.modal = ModalState::SavePathPicker(picker);
                    }
                    KeyCode::Char('.') => {
                        picker.show_hidden = !picker.show_hidden;
                        picker.reload();
                        self.modal = ModalState::SavePathPicker(picker);
                    }
                    KeyCode::Char('s') | KeyCode::Char(' ') => {
                        let full = picker.current_dir.join(&picker.filename);
                        self.modal = picker.into_modal(full.to_string_lossy().to_string());
                    }
                    KeyCode::Enter | KeyCode::Right => {
                        if let Some(entry) = picker.entries.get(picker.selected).cloned() {
                            if entry.is_dir {
                                picker.current_dir = entry.path;
                                picker.reload();
                                self.modal = ModalState::SavePathPicker(picker);
                            } else {
                                let chosen = entry.path.to_string_lossy().to_string();
                                self.modal = picker.into_modal(chosen);
                            }
                        } else {
                            let full = picker.current_dir.join(&picker.filename);
                            self.modal = picker.into_modal(full.to_string_lossy().to_string());
                        }
                    }
                    _ => {
                        self.modal = ModalState::SavePathPicker(picker);
                    }
                }
            }
            ModalState::ConnectionForm(mut form) => {
                if form.profile.kind.is_file_based()
                    && (key.code == KeyCode::F(4)
                        || ((key.modifiers.contains(KeyModifiers::ALT)
                            || key.modifiers.contains(KeyModifiers::CONTROL))
                            && matches!(key.code, KeyCode::Char('o') | KeyCode::Char('f'))))
                {
                    self.modal = ModalState::FilePicker(FilePickerState::open(form));
                    return;
                }
                if self.handle_connection_form_key(&mut form, key) {
                    self.modal = ModalState::ConnectionForm(form);
                }
            }
            ModalState::RowDetail { row_index, mut scroll } => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {}
                KeyCode::Up | KeyCode::Char('k') => {
                    scroll = scroll.saturating_sub(1);
                    self.modal = ModalState::RowDetail { row_index, scroll };
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    scroll += 1;
                    self.modal = ModalState::RowDetail { row_index, scroll };
                }
                KeyCode::Char('y') => {
                    self.copy_selected_result_rows();
                    self.modal = ModalState::RowDetail { row_index, scroll };
                }
                _ => {
                    self.modal = ModalState::RowDetail { row_index, scroll };
                }
            },
            ModalState::FilePicker(mut picker) => {
                match key.code {
                    KeyCode::Esc => match picker.purpose {
                        FilePickerPurpose::SqliteConnection(form) => {
                            self.modal = ModalState::ConnectionForm(form);
                        }
                        FilePickerPurpose::OpenSqlFile => {}
                    },
                    KeyCode::Up | KeyCode::Char('k') => {
                        picker.selected = picker.selected.saturating_sub(1);
                        self.modal = ModalState::FilePicker(picker);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if picker.selected + 1 < picker.entries.len() {
                            picker.selected += 1;
                        }
                        self.modal = ModalState::FilePicker(picker);
                    }
                    KeyCode::PageUp => {
                        picker.selected = picker.selected.saturating_sub(10);
                        self.modal = ModalState::FilePicker(picker);
                    }
                    KeyCode::PageDown => {
                        if !picker.entries.is_empty() {
                            picker.selected = (picker.selected + 10).min(picker.entries.len() - 1);
                        }
                        self.modal = ModalState::FilePicker(picker);
                    }
                    KeyCode::Backspace | KeyCode::Left => {
                        if let Some(parent) = picker.current_dir.parent() {
                            picker.current_dir = parent.to_path_buf();
                            picker.reload();
                        }
                        self.modal = ModalState::FilePicker(picker);
                    }
                    KeyCode::Char('~') => {
                        if let Some(home) = dirs::home_dir() {
                            picker.current_dir = home;
                            picker.reload();
                        }
                        self.modal = ModalState::FilePicker(picker);
                    }
                    KeyCode::Char('.') => {
                        picker.show_hidden = !picker.show_hidden;
                        picker.reload();
                        self.modal = ModalState::FilePicker(picker);
                    }
                    KeyCode::Enter | KeyCode::Right => {
                        if let Some(entry) = picker.entries.get(picker.selected).cloned() {
                            if entry.is_dir {
                                picker.current_dir = entry.path;
                                picker.reload();
                                self.modal = ModalState::FilePicker(picker);
                            } else {
                                match picker.purpose {
                                    FilePickerPurpose::SqliteConnection(mut form) => {
                                        form.profile.database =
                                            entry.path.to_string_lossy().to_string();
                                        if form.profile.name.trim().is_empty() {
                                            if let Some(stem) = entry.path.file_stem() {
                                                form.profile.name =
                                                    stem.to_string_lossy().to_string();
                                            }
                                        }
                                        form.active_field = 2;
                                        self.modal = ModalState::ConnectionForm(form);
                                    }
                                    FilePickerPurpose::OpenSqlFile => {
                                        match fs::read_to_string(&entry.path) {
                                            Ok(sql_content) => {
                                                if !self.editor().text().trim().is_empty() {
                                                    self.new_editor_tab();
                                                }
                                                self.editor_mut().set_text(&sql_content);
                                                if let Some(fname) = entry.path.file_name() {
                                                    self.editors[self.active_editor_tab].title =
                                                        fname.to_string_lossy().to_string();
                                                }
                                                self.main_tab = MainTab::Editor;
                                                self.focus = FocusPane::MainPanel;
                                                self.save_editor_session();
                                                self.status_message = format!(
                                                    "SQL file loaded: {}",
                                                    entry.path.display()
                                                );
                                            }
                                            Err(e) => {
                                                self.modal = ModalState::Message {
                                                    title: tr(
                                                        self.settings.language,
                                                        "파일 열기 실패",
                                                        "Open File Failed",
                                                    )
                                                    .to_string(),
                                                    body: format!("{:#}", e),
                                                    is_error: true,
                                                };
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            self.modal = ModalState::FilePicker(picker);
                        }
                    }
                    _ => {
                        self.modal = ModalState::FilePicker(picker);
                    }
                }
            }
        }
    }

    pub(super) fn handle_connection_form_key(
        &mut self,
        form: &mut ConnectionFormState,
        key: KeyEvent,
    ) -> bool {
        match key.code {
            KeyCode::Esc => return false,
            KeyCode::Tab | KeyCode::Down => {
                form.next_field();
                return true;
            }
            KeyCode::BackTab | KeyCode::Up => {
                form.prev_field();
                return true;
            }
            KeyCode::Enter => {
                if form.profile.name.trim().is_empty() {
                    form.profile.name = if form.profile.database.trim().is_empty() {
                        format!("{}-conn", form.profile.kind.short_tag().to_lowercase())
                    } else {
                        form.profile.database.clone()
                    };
                }
                form.profile.port = form
                    .port_buf
                    .trim()
                    .parse::<u16>()
                    .unwrap_or_else(|_| form.profile.kind.default_port());
                form.profile.ssh_port = form
                    .ssh_port_buf
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(22);

                if let Some(idx) = form.editing_index {
                    if idx < self.profiles.len() {
                        self.profiles[idx] = form.profile.clone();
                        self.selected_profile = idx;
                    }
                } else {
                    self.profiles.push(form.profile.clone());
                    self.selected_profile = self.profiles.len().saturating_sub(1);
                }
                if let Err(e) = self.config_store.save_connections(&self.profiles) {
                    self.status_message = format!("연결 저장 오류: {}", e);
                } else {
                    self.status_message = "연결 정보가 저장되었습니다.".to_string();
                }
                return false;
            }
            _ => {}
        }

        if form.active_field == 0 {
            match key.code {
                KeyCode::Left => {
                    form.profile.kind = form.profile.kind.prev();
                    let p = form.profile.kind.default_port();
                    form.profile.port = p;
                    form.port_buf = if p == 0 { String::new() } else { p.to_string() };
                }
                KeyCode::Right | KeyCode::Char(' ') => {
                    form.profile.kind = form.profile.kind.next();
                    let p = form.profile.kind.default_port();
                    form.profile.port = p;
                    form.port_buf = if p == 0 { String::new() } else { p.to_string() };
                }
                _ => {}
            }
            return true;
        }

        if form.profile.kind.is_file_based() {
            match form.active_field {
                1 => apply_input_key(&mut form.profile.name, key),
                2 => apply_input_key(&mut form.profile.database, key),
                3 => {
                    if matches!(key.code, KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')) {
                        form.profile.read_only = !form.profile.read_only;
                    }
                }
                4 => match key.code {
                    KeyCode::Left => form.profile.env_tag = form.profile.env_tag.prev(),
                    KeyCode::Right | KeyCode::Char(' ') => {
                        form.profile.env_tag = form.profile.env_tag.next()
                    }
                    _ => {}
                },
                _ => {}
            }
        } else {
            match form.active_field {
                1 => apply_input_key(&mut form.profile.name, key),
                2 => apply_input_key(&mut form.profile.host, key),
                3 => {
                    if matches!(key.code, KeyCode::Char(c) if c.is_ascii_digit()) {
                        if let KeyCode::Char(c) = key.code {
                            form.port_buf.push(c);
                        }
                    } else if key.code == KeyCode::Backspace {
                        form.port_buf.pop();
                    }
                }
                4 => apply_input_key(&mut form.profile.database, key),
                5 => apply_input_key(&mut form.profile.username, key),
                6 => apply_input_key(&mut form.profile.password, key),
                7 => {
                    if matches!(
                        key.code,
                        KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                    ) {
                        form.profile.save_password = !form.profile.save_password;
                    }
                }
                8 => {
                    if matches!(
                        key.code,
                        KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                    ) {
                        form.profile.read_only = !form.profile.read_only;
                    }
                }
                9 => {
                    if matches!(
                        key.code,
                        KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                    ) {
                        form.profile.ssh_enabled = !form.profile.ssh_enabled;
                    }
                }
                10 => apply_input_key(&mut form.profile.ssh_host, key),
                11 => {
                    if matches!(key.code, KeyCode::Char(c) if c.is_ascii_digit()) {
                        if let KeyCode::Char(c) = key.code {
                            form.ssh_port_buf.push(c);
                        }
                    } else if key.code == KeyCode::Backspace {
                        form.ssh_port_buf.pop();
                    }
                }
                12 => apply_input_key(&mut form.profile.ssh_user, key),
                13 => apply_input_key(&mut form.profile.ssh_key_path, key),
                14 => match key.code {
                    KeyCode::Left => form.profile.env_tag = form.profile.env_tag.prev(),
                    KeyCode::Right | KeyCode::Char(' ') => {
                        form.profile.env_tag = form.profile.env_tag.next()
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        true
    }

    pub(super) fn handle_connections_key(&mut self, key: KeyEvent) {
        if self.settings.keybindings.settings.matches(&key) {
            self.modal = ModalState::Settings {
                active_field: 0,
                capturing_key: false,
            };
            return;
        }
        if self.settings.keybindings.help.matches(&key) {
            self.modal = ModalState::Help;
            return;
        }
        if self.settings.keybindings.quit.matches(&key) {
            self.should_quit = true;
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::F(1) | KeyCode::Char('?') => self.modal = ModalState::Help,
            KeyCode::F(10) | KeyCode::Char('s') => {
                self.modal = ModalState::Settings {
                    active_field: 0,
                    capturing_key: false,
                };
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.selected_profile = self.selected_profile.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.selected_profile + 1 < self.profiles.len() {
                    self.selected_profile += 1;
                }
            }
            KeyCode::Char('n') => {
                self.modal = ModalState::ConnectionForm(ConnectionFormState::new_create());
            }
            KeyCode::Char('e') => {
                if let Some(p) = self.profiles.get(self.selected_profile).cloned() {
                    self.modal = ModalState::ConnectionForm(ConnectionFormState::new_edit(
                        self.selected_profile,
                        p,
                    ));
                }
            }
            KeyCode::Char('d') => {
                if !self.profiles.is_empty() && self.selected_profile < self.profiles.len() {
                    let removed = self.profiles.remove(self.selected_profile);
                    self.config_store.delete_editor_session_for(&removed.id);
                    if self.selected_profile >= self.profiles.len() {
                        self.selected_profile = self.profiles.len().saturating_sub(1);
                    }
                    let _ = self.config_store.save_connections(&self.profiles);
                    self.status_message = "선택한 연결을 삭제했습니다.".to_string();
                }
            }
            KeyCode::Char('t') => {
                if let Some(p) = self.profiles.get(self.selected_profile).cloned() {
                    self.test_connection(p);
                }
            }
            KeyCode::Enter => {
                if let Some(p) = self.profiles.get(self.selected_profile).cloned() {
                    self.connect_profile(p);
                }
            }
            _ => {}
        }
    }

    pub(super) fn handle_workspace_key(&mut self, key: KeyEvent) {
        let is_editor_active =
            self.focus == FocusPane::MainPanel && self.main_tab == MainTab::Editor;
        let is_editor_typing = is_editor_active
            && (self.editor().mode == EditorMode::Text
                || self.editor().vim_submode == VimSubMode::Insert);

        if self.focus == FocusPane::Explorer && self.explorer_filter_active {
            match key.code {
                KeyCode::Esc => {
                    self.explorer_filter.clear();
                    self.explorer_filter_active = false;
                    self.rebuild_explorer_items();
                }
                KeyCode::Enter => {
                    self.explorer_filter_active = false;
                }
                KeyCode::Backspace => {
                    self.explorer_filter.pop();
                    self.rebuild_explorer_items();
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.explorer_filter.push(c);
                    self.rebuild_explorer_items();
                }
                _ => {}
            }
            return;
        }

        if self.focus == FocusPane::Results && self.result_search_active {
            match key.code {
                KeyCode::Esc => {
                    self.result_search.clear();
                    self.result_search_active = false;
                }
                KeyCode::Enter => {
                    self.result_search_active = false;
                }
                KeyCode::Backspace => {
                    self.result_search.pop();
                    self.jump_result_search(true, true);
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.result_search.push(c);
                    self.jump_result_search(true, true);
                }
                _ => {}
            }
            return;
        }

        if let Some((prefix, mut buf)) = self.vim_cmdline.take() {
            match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if prefix == '/' {
                        if !buf.is_empty() {
                            self.vim_last_search = buf.clone();
                            self.jump_editor_search(&buf, true, false);
                        }
                    } else if prefix == ':' {
                        self.execute_vim_command(&buf);
                    }
                }
                KeyCode::Backspace => {
                    if buf.pop().is_some() {
                        self.vim_cmdline = Some((prefix, buf));
                    }
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    buf.push(c);
                    if prefix == '/' {
                        self.jump_editor_search(&buf, true, false);
                    }
                    self.vim_cmdline = Some((prefix, buf));
                }
                _ => {
                    self.vim_cmdline = Some((prefix, buf));
                }
            }
            return;
        }

        if is_editor_active && self.autocomplete.is_some() {
            match key.code {
                KeyCode::Esc => {
                    self.autocomplete = None;
                    if self.editor().mode == EditorMode::Vim
                        && self.editor().vim_submode == VimSubMode::Insert
                    {
                        self.editor_mut().handle_key(key);
                    }
                    return;
                }
                KeyCode::Up => {
                    if let Some(ac) = &mut self.autocomplete {
                        ac.selected = ac.selected.saturating_sub(1);
                    }
                    return;
                }
                KeyCode::Down => {
                    if let Some(ac) = &mut self.autocomplete {
                        if ac.selected + 1 < ac.items.len() {
                            ac.selected += 1;
                        }
                    }
                    return;
                }
                KeyCode::Tab => {
                    self.accept_autocomplete();
                    return;
                }
                KeyCode::Enter => {
                    if self.settings.autocomplete_enter {
                        self.accept_autocomplete();
                        return;
                    }
                    self.autocomplete = None;
                }
                KeyCode::Char(_) | KeyCode::Backspace if is_editor_typing => {
                    self.editor_mut().handle_key(key);
                    self.maybe_live_autocomplete(key);
                    return;
                }
                _ => {
                    self.autocomplete = None;
                }
            }
        }

        if is_editor_active
            && self.editor().mode == EditorMode::Vim
            && self.editor().vim_submode == VimSubMode::Normal
            && self.autocomplete.is_none()
        {
            match key.code {
                KeyCode::Char('/') => {
                    self.vim_search_hidden = false;
                    self.vim_cmdline = Some(('/', String::new()));
                    return;
                }
                KeyCode::Char(':') => {
                    self.vim_cmdline = Some((':', String::new()));
                    return;
                }
                KeyCode::Char('*') => {
                    if let Some(word) = self.editor().word_under_cursor() {
                        self.vim_last_search = word.clone();
                        self.vim_search_hidden = false;
                        self.jump_editor_search(&word, true, true);
                    }
                    return;
                }
                KeyCode::Char('#') => {
                    if let Some(word) = self.editor().word_under_cursor() {
                        self.vim_last_search = word.clone();
                        self.vim_search_hidden = false;
                        self.jump_editor_search(&word, false, true);
                    }
                    return;
                }
                KeyCode::Char('n') if !self.vim_last_search.is_empty() => {
                    let q = self.vim_last_search.clone();
                    self.vim_search_hidden = false;
                    self.jump_editor_search(&q, true, true);
                    return;
                }
                KeyCode::Char('N') if !self.vim_last_search.is_empty() => {
                    let q = self.vim_last_search.clone();
                    self.vim_search_hidden = false;
                    self.jump_editor_search(&q, false, true);
                    return;
                }
                _ => {}
            }
        }

        // 사용자 설정 단축키 우선 처리 (브라우저/Antigravity Remote 충돌 회피 기본값 포함)
        if let Some(action) = self.settings.keybindings.match_action(&key) {
            self.execute_key_action(action);
            return;
        }

        // 전역 기능 키 (F1~F10, Tab/BackTab, Ctrl+Enter) 폴백
        match key.code {
            KeyCode::F(1) => {
                self.modal = ModalState::Help;
                return;
            }
            KeyCode::F(2) => {
                self.toggle_main_tab();
                return;
            }
            KeyCode::F(3) => {
                self.toggle_editor_mode();
                return;
            }
            KeyCode::F(4) => {
                self.preview_selected_table();
                return;
            }
            KeyCode::F(5) => {
                self.request_execute_sql();
                return;
            }
            KeyCode::F(6) => {
                self.request_execute_current_line();
                return;
            }
            KeyCode::F(7) => {
                self.new_editor_tab();
                return;
            }
            KeyCode::F(8) => {
                self.next_editor_tab();
                return;
            }
            KeyCode::F(9) => {
                self.save_editor_session();
                self.screen = Screen::Connections;
                return;
            }
            KeyCode::F(10) => {
                self.modal = ModalState::Settings {
                    active_field: 0,
                    capturing_key: false,
                };
                return;
            }
            KeyCode::Tab if !is_editor_typing => {
                self.focus = self.focus.next();
                return;
            }
            KeyCode::BackTab => {
                self.focus = self.focus.prev();
                return;
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.request_execute_current_line();
                return;
            }
            _ => {}
        }

        if !is_editor_active {
            match key.code {
                KeyCode::Char('q') => {
                    self.should_quit = true;
                    return;
                }
                KeyCode::Char('?') => {
                    self.modal = ModalState::Help;
                    return;
                }
                KeyCode::Char('c') => {
                    self.save_editor_session();
                    self.screen = Screen::Connections;
                    return;
                }
                KeyCode::Char('1') => {
                    self.focus = FocusPane::Explorer;
                    return;
                }
                KeyCode::Char('2') => {
                    self.focus = FocusPane::MainPanel;
                    return;
                }
                KeyCode::Char('3') => {
                    self.focus = FocusPane::Results;
                    return;
                }
                _ => {}
            }
        }

        match self.focus {
            FocusPane::Explorer => self.handle_explorer_key(key),
            FocusPane::MainPanel => match self.main_tab {
                MainTab::Editor => {
                    self.editor_mut().handle_key(key);
                    if is_editor_typing {
                        self.maybe_live_autocomplete(key);
                    }
                }
                MainTab::Structure => match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.structure_scroll = self.structure_scroll.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.structure_scroll += 1;
                    }
                    KeyCode::Char('x') | KeyCode::Char('d') => {
                        self.export_current_table_ddl();
                    }
                    _ => {}
                },
            },
            FocusPane::Results => self.handle_results_key(key),
        }
    }

    pub(super) fn execute_key_action(&mut self, action: KeyAction) {
        match action {
            KeyAction::RunAll => self.request_execute_sql(),
            KeyAction::RunLine => self.request_execute_current_line(),
            KeyAction::ToggleMainTab => self.toggle_main_tab(),
            KeyAction::ToggleEditorMode => self.toggle_editor_mode(),
            KeyAction::NewTab => self.new_editor_tab(),
            KeyAction::CloseTab => self.close_editor_tab(),
            KeyAction::NextTab => self.next_editor_tab(),
            KeyAction::PrevTab => self.prev_editor_tab(),
            KeyAction::FormatSql => self.format_editor_sql(),
            KeyAction::SaveQuery => {
                if self.editor().text().trim().is_empty() {
                    self.status_message = tr(
                        self.settings.language,
                        "저장할 SQL을 먼저 입력하세요.",
                        "Enter SQL to save first.",
                    )
                    .to_string();
                } else {
                    self.modal = ModalState::SaveQuery {
                        name: String::new(),
                        to_file: false,
                        path: "query.sql".to_string(),
                    };
                }
            }
            KeyAction::LoadQuery => {
                self.modal = ModalState::SavedQueries { selected: 0 };
            }
            KeyAction::ClearEditor => {
                self.editor_mut().clear();
                self.save_editor_session();
            }
            KeyAction::History => {
                self.modal = ModalState::History {
                    selected: 0,
                    filter: String::new(),
                    filter_active: false,
                };
            }
            KeyAction::SqlHelp => {
                self.modal = ModalState::SqlHelp {
                    query: String::new(),
                    selected: 0,
                    all_dbs: false,
                };
            }
            KeyAction::Connections => {
                self.save_editor_session();
                self.screen = Screen::Connections;
            }
            KeyAction::Settings => {
                self.modal = ModalState::Settings {
                    active_field: 0,
                    capturing_key: false,
                };
            }
            KeyAction::Help => {
                self.modal = ModalState::Help;
            }
            KeyAction::Quit => {
                self.should_quit = true;
            }
            KeyAction::CopySelection => match self.focus {
                FocusPane::MainPanel if self.main_tab == MainTab::Editor => {
                    if self.editor().selected_text().is_some() {
                        self.copy_editor_selection();
                    } else {
                        let stmt = self.editor().current_statement();
                        let text = if stmt.trim().is_empty() {
                            self.editor().text()
                        } else {
                            stmt
                        };
                        if !text.trim().is_empty() {
                            copy_to_clipboard(&text);
                            self.last_copied = Some(text);
                            self.status_message = tr(
                                self.settings.language,
                                "현재 SQL을 클립보드에 복사했습니다.",
                                "Copied current SQL to clipboard.",
                            )
                            .to_string();
                        }
                    }
                }
                FocusPane::Results => {
                    self.copy_selected_result_rows();
                }
                _ => {}
            },
            KeyAction::FocusExplorer => self.focus = FocusPane::Explorer,
            KeyAction::FocusMain => self.focus = FocusPane::MainPanel,
            KeyAction::FocusResults => self.focus = FocusPane::Results,
            KeyAction::Autocomplete => self.trigger_autocomplete(),
            KeyAction::ToggleAutoCommit => self.toggle_auto_commit(),
            KeyAction::CommitTx => self.commit_transaction(),
            KeyAction::RollbackTx => self.rollback_transaction(),
            KeyAction::ExplainQuery => self.explain_current_statement(),
        }
    }


    pub(super) fn handle_explorer_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.explorer_selected = self.explorer_selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.explorer_selected + 1 < self.explorer_items.len() {
                    self.explorer_selected += 1;
                }
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Char(' ') => {
                if let Some(item) = self.explorer_items.get(self.explorer_selected).cloned() {
                    match item {
                        ExplorerItem::Schema { name, expanded } => {
                            if expanded {
                                self.expanded_schemas.remove(&name);
                                self.rebuild_explorer_items();
                            } else {
                                self.expanded_schemas.insert(name.clone());
                                self.rebuild_explorer_items();
                                if !self.tables_by_schema.contains_key(&name) {
                                    self.load_tables_for_schema(name);
                                }
                            }
                        }
                        ExplorerItem::Table { schema, summary } => {
                            self.load_table_detail(schema, summary.name);
                        }
                    }
                }
            }
            KeyCode::Char('p') => {
                self.preview_selected_table();
            }
            KeyCode::Char('i') => {
                self.insert_table_template(false);
            }
            KeyCode::Char('u') => {
                self.insert_table_template(true);
            }
            KeyCode::Char('r') => {
                if let Some(ExplorerItem::Schema { name, .. }) =
                    self.explorer_items.get(self.explorer_selected).cloned()
                {
                    self.load_tables_for_schema(name);
                } else if let Some(first) = self.schemas.first().cloned() {
                    self.load_tables_for_schema(first);
                }
            }
            KeyCode::Char('/') => {
                self.explorer_filter_active = true;
            }
            KeyCode::Esc if !self.explorer_filter.is_empty() => {
                self.explorer_filter.clear();
                self.rebuild_explorer_items();
            }
            _ => {}
        }
    }

    pub(super) fn handle_results_key(&mut self, key: KeyEvent) {
        let Some(res) = &self.query_result else {
            return;
        };
        let row_count = res.rows.len();
        let has_more = res.has_more;
        let col_count = res.columns.len();
        let can_page = self.paged_sql_base.is_some();
        let step = self.result_viewport_rows.max(1);

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                if self.result_row > 0 {
                    self.result_row -= 1;
                } else if can_page && self.result_page > 0 {
                    self.load_result_page(self.result_page - 1, true);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.result_row + 1 < row_count {
                    self.result_row += 1;
                } else if can_page && has_more {
                    self.load_result_page(self.result_page + 1, false);
                }
            }
            KeyCode::PageUp => {
                if self.result_row > 0 {
                    self.result_row = self.result_row.saturating_sub(step);
                } else if can_page && self.result_page > 0 {
                    self.load_result_page(self.result_page - 1, true);
                }
            }
            KeyCode::PageDown => {
                if row_count > 0 && self.result_row + 1 < row_count {
                    self.result_row = (self.result_row + step).min(row_count - 1);
                } else if can_page && has_more {
                    self.load_result_page(self.result_page + 1, false);
                }
            }
            KeyCode::Char(']') | KeyCode::Char('n') => {
                if !self.result_search.is_empty() && key.code == KeyCode::Char('n') {
                    self.jump_result_search(true, false);
                } else if can_page && has_more {
                    self.load_result_page(self.result_page + 1, false);
                }
            }
            KeyCode::Char('[') | KeyCode::Char('p') => {
                if can_page && self.result_page > 0 {
                    self.load_result_page(self.result_page - 1, false);
                }
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.result_col_offset = self.result_col_offset.saturating_sub(1);
            }
            KeyCode::Right | KeyCode::Char('l') => {
                if self.result_col_offset + 1 < col_count {
                    self.result_col_offset += 1;
                }
            }
            KeyCode::Char('x') => {
                self.modal = ModalState::Export {
                    path: "query_result.csv".to_string(),
                    format: ExportFormat::Csv,
                };
            }
            KeyCode::Char('y') => {
                self.copy_selected_result_rows();
            }
            KeyCode::Char('Y') => {
                self.copy_current_result_cell();
            }
            KeyCode::Char('s') => {
                let col_idx = self.result_col_offset;
                self.sort_results_by_col(col_idx);
            }
            KeyCode::Char('/') => {
                self.result_search_active = true;
            }
            KeyCode::Esc if !self.result_search.is_empty() => {
                self.result_search.clear();
            }
            KeyCode::Char('N') if !self.result_search.is_empty() => {
                self.jump_result_search(false, false);
            }
            KeyCode::Enter => {
                if !res.rows.is_empty() {
                    self.modal = ModalState::RowDetail {
                        row_index: self.result_row.min(res.rows.len() - 1),
                        scroll: 0,
                    };
                }
            }
            _ => {}
        }
    }

    pub(super) fn jump_editor_search(&mut self, query: &str, forward: bool, skip_current: bool) {
        if query.is_empty() {
            return;
        }
        let ignore_case = self.settings.vim_ignore_case;
        let q = if ignore_case {
            query.to_ascii_lowercase()
        } else {
            query.to_string()
        };
        let ed = self.editor();
        let total = ed.lines.len();
        if total == 0 {
            return;
        }
        let mut matches: Vec<(usize, usize)> = Vec::new();
        for (r_idx, line) in ed.lines.iter().enumerate() {
            let haystack = if ignore_case {
                line.to_ascii_lowercase()
            } else {
                line.clone()
            };
            let mut search_from = 0usize;
            while let Some(pos) = haystack[search_from..].find(&q) {
                let byte_pos = search_from + pos;
                let char_col = line[..byte_pos].chars().count();
                matches.push((r_idx, char_col));
                search_from = byte_pos + q.len().max(1);
            }
        }
        if matches.is_empty() {
            self.status_message = format!("일치 항목 없음: /{query}");
            return;
        }
        let cur = (ed.cursor_row, ed.cursor_col);
        let chosen = if forward {
            matches
                .iter()
                .find(|&&pos| if skip_current { pos > cur } else { pos >= cur })
                .copied()
                .unwrap_or(matches[0])
        } else {
            matches
                .iter()
                .rev()
                .find(|&&pos| if skip_current { pos < cur } else { pos <= cur })
                .copied()
                .unwrap_or(*matches.last().unwrap())
        };
        let ed_mut = self.editor_mut();
        ed_mut.cursor_row = chosen.0;
        ed_mut.cursor_col = chosen.1;
        ed_mut.follow_cursor = true;
        self.status_message = format!("/{query} ({}건)", matches.len());
    }

    pub(super) fn execute_vim_command(&mut self, raw: &str) {
        let cmd = raw.trim();
        if cmd.is_empty() {
            return;
        }
        if let Ok(line_num) = cmd.parse::<usize>() {
            let max_row = self.editor().lines.len().saturating_sub(1);
            let target = line_num.saturating_sub(1).min(max_row);
            let ed = self.editor_mut();
            ed.cursor_row = target;
            ed.cursor_col = 0;
            ed.follow_cursor = true;
            self.status_message = format!("{}번 줄로 이동했습니다.", target + 1);
            return;
        }
        if cmd == "w" {
            let title = &self.editors[self.active_editor_tab].title;
            let default_path = if title.ends_with(".sql") {
                title.clone()
            } else {
                format!("{}.sql", sanitize_filename(title))
            };
            self.modal = ModalState::SaveSqlFile {
                path: default_path,
                sql: self.editor().text(),
            };
            return;
        }
        if let Some(path) = cmd.strip_prefix("w ").map(str::trim).filter(|p| !p.is_empty()) {
            let sql = self.editor().text();
            match write_sql_to_file(path, &sql) {
                Ok(saved) => {
                    if let Some(fname) = saved.file_name().and_then(|n| n.to_str()) {
                        self.editors[self.active_editor_tab].title = fname.to_string();
                        self.save_editor_session();
                    }
                    self.status_message = format!("'{}' 파일로 저장했습니다.", saved.display());
                }
                Err(e) => {
                    self.status_message = format!("파일 저장 실패 ({}): {}", path, e);
                }
            }
            return;
        }
        if let Some(path) = cmd.strip_prefix("wq ").map(str::trim).filter(|p| !p.is_empty()) {
            let sql = self.editor().text();
            match write_sql_to_file(path, &sql) {
                Ok(saved) => {
                    self.status_message = format!("'{}' 파일로 저장했습니다.", saved.display());
                    if self.editors.len() > 1 {
                        self.close_editor_tab();
                    } else {
                        self.should_quit = true;
                    }
                }
                Err(e) => {
                    self.status_message = format!("파일 저장 실패 ({}): {}", path, e);
                }
            }
            return;
        }
        if cmd == "e" {
            self.modal = ModalState::FilePicker(FilePickerState::open_sql_file());
            return;
        }
        if let Some(path) = cmd.strip_prefix("e ").map(str::trim).filter(|p| !p.is_empty()) {
            let expanded = if let Some(rest) = path.strip_prefix("~/") {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(rest)
            } else {
                PathBuf::from(path)
            };
            match fs::read_to_string(&expanded) {
                Ok(content) => {
                    let fname = expanded
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("query.sql")
                        .to_string();
                    self.editor_mut().set_text(&content);
                    self.editors[self.active_editor_tab].title = fname.clone();
                    self.save_editor_session();
                    self.status_message = format!("'{}' 파일을 열었습니다.", fname);
                }
                Err(e) => {
                    self.status_message = format!("파일 열기 실패 ({}): {}", path, e);
                }
            }
            return;
        }
        match cmd {
            "q" => {
                if self.editors.len() > 1 {
                    self.close_editor_tab();
                } else {
                    self.status_message =
                        "마지막 탭입니다. 종료하려면 :q! 또는 :qa를 입력하세요.".to_string();
                }
            }
            "q!" | "qa" | "qa!" => {
                self.should_quit = true;
            }
            "wq" => {
                let title = &self.editors[self.active_editor_tab].title;
                let default_path = if title.ends_with(".sql") {
                    title.clone()
                } else {
                    format!("{}.sql", sanitize_filename(title))
                };
                self.modal = ModalState::SaveSqlFile {
                    path: default_path,
                    sql: self.editor().text(),
                };
            }
            "tabnew" | "new" => self.new_editor_tab(),
            "bd" | "tabclose" => self.close_editor_tab(),
            "fmt" | "format" => self.format_editor_sql(),
            "noh" | "nohlsearch" => {
                self.vim_search_hidden = true;
                self.status_message = "검색 강조를 해제했습니다.".to_string();
            }
            "set ic" | "set ignorecase" => {
                self.settings.vim_ignore_case = true;
                let _ = self.config_store.save_settings(&self.settings);
                self.status_message = "VIM ignorecase 활성화 (ic)".to_string();
            }
            "set noic" | "set noignorecase" => {
                self.settings.vim_ignore_case = false;
                let _ = self.config_store.save_settings(&self.settings);
                self.status_message = "VIM ignorecase 비활성화 (noic)".to_string();
            }
            "set ic!" | "set ignorecase!" => {
                self.settings.vim_ignore_case = !self.settings.vim_ignore_case;
                let _ = self.config_store.save_settings(&self.settings);
                self.status_message = format!("VIM ignorecase = {}", self.settings.vim_ignore_case);
            }
            "set hls" | "set hlsearch" => {
                self.settings.vim_hlsearch = true;
                self.vim_search_hidden = false;
                let _ = self.config_store.save_settings(&self.settings);
                self.status_message = "VIM hlsearch 활성화 (hls)".to_string();
            }
            "set nohls" | "set nohlsearch" => {
                self.settings.vim_hlsearch = false;
                let _ = self.config_store.save_settings(&self.settings);
                self.status_message = "VIM hlsearch 비활성화 (nohls)".to_string();
            }
            "set hls!" | "set hlsearch!" => {
                self.settings.vim_hlsearch = !self.settings.vim_hlsearch;
                if self.settings.vim_hlsearch {
                    self.vim_search_hidden = false;
                }
                let _ = self.config_store.save_settings(&self.settings);
                self.status_message = format!("VIM hlsearch = {}", self.settings.vim_hlsearch);
            }
            _ => {
                self.status_message = format!("알 수 없는 VIM 명령: :{cmd}");
            }
        }
    }

    pub(super) fn jump_result_search(&mut self, forward: bool, include_current: bool) {
        let q = self.result_search.trim().to_ascii_lowercase();
        if q.is_empty() {
            return;
        }
        let Some(res) = &self.query_result else {
            return;
        };
        if res.rows.is_empty() {
            return;
        }
        let total = res.rows.len();
        let start = self.result_row.min(total - 1);
        let offset_start = if include_current { 0 } else { 1 };
        for step in offset_start..total {
            let idx = if forward {
                (start + step) % total
            } else {
                (start + total - step) % total
            };
            if res.rows[idx]
                .iter()
                .any(|cell| cell.to_ascii_lowercase().contains(&q))
            {
                self.result_row = idx;
                self.result_sel_anchor = None;
                return;
            }
        }
    }

}
