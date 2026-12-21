// DB 접속, 쿼리 실행, 페이징, 트랜잭션, 자동완성 및 내보내기 작업을 담당하는 모듈

use super::*;

impl App {
    pub fn start_update_check(&self) {
        let tx = self.async_tx.clone();
        std::thread::spawn(move || {
            if let Some(info) = crate::updater::check_latest_release_blocking() {
                let _ = tx.send(AsyncEvent::UpdateAvailable(info));
            }
        });
    }

    pub fn install_update(&mut self, info: crate::updater::UpdateInfo) {
        self.is_busy = true;
        self.status_message = format!("{} 다운로드 및 설치 중...", info.version);
        let tx = self.async_tx.clone();
        self.busy_abort = Some(
            tokio::spawn(async move {
                let res = crate::updater::download_and_install(&info)
                    .await
                    .map_err(|e| format!("{:#}", e));
                let _ = tx.send(AsyncEvent::UpdateFinished(res));
            })
            .abort_handle(),
        );
    }

    pub fn explain_current_statement(&mut self) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        let sql = self.editor().current_statement();
        if sql.trim().is_empty() {
            self.status_message = tr(
                self.settings.language,
                "실행 계획을 조회할 SQL을 입력하세요.",
                "Enter SQL to explain first.",
            )
            .to_string();
            return;
        }
        self.paged_sql_base = None;
        self.result_page = 0;
        self.is_busy = true;
        self.status_message = tr(
            self.settings.language,
            "실행 계획(EXPLAIN) 조회 중...",
            "Fetching EXPLAIN plan...",
        )
        .to_string();
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.explain_query(&sql).await {
                Ok(res) => {
                    let _ = tx.send(AsyncEvent::QueryFinished(res));
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!("{:#}", e)));
                }
            }
        }).abort_handle());
    }

    pub fn toggle_auto_commit(&mut self) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        let next = !self.auto_commit;
        self.auto_commit = next;
        let lang = self.settings.language;
        let msg = if next {
            tr(lang, "Auto-Commit ON (자동 커밋 활성화).", "Auto-Commit ON.").to_string()
        } else {
            tr(
                lang,
                "Auto-Commit OFF (수동 트랜잭션 모드 — COMMIT/ROLLBACK 필요).",
                "Auto-Commit OFF (manual transaction mode).",
            )
            .to_string()
        };
        self.is_busy = true;
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.set_auto_commit(next).await {
                Ok(()) => {
                    let _ = tx.send(AsyncEvent::TxFinished(msg));
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!("{:#}", e)));
                }
            }
        }).abort_handle());
    }

    pub fn commit_transaction(&mut self) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        let msg = tr(
            self.settings.language,
            "트랜잭션 COMMIT 완료.",
            "Transaction committed.",
        )
        .to_string();
        self.is_busy = true;
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.commit().await {
                Ok(()) => {
                    let _ = tx.send(AsyncEvent::TxFinished(msg));
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!("{:#}", e)));
                }
            }
        }).abort_handle());
    }

    pub fn rollback_transaction(&mut self) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        let msg = tr(
            self.settings.language,
            "트랜잭션 ROLLBACK 완료.",
            "Transaction rolled back.",
        )
        .to_string();
        self.is_busy = true;
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.rollback().await {
                Ok(()) => {
                    let _ = tx.send(AsyncEvent::TxFinished(msg));
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!("{:#}", e)));
                }
            }
        }).abort_handle());
    }

    pub fn trigger_autocomplete(&mut self) {
        self.focus = FocusPane::MainPanel;
        self.main_tab = MainTab::Editor;
        self.prefetch_referenced_table_columns();
        self.refresh_autocomplete();
        if self.autocomplete.is_none() {
            self.status_message = tr(
                self.settings.language,
                "일치하는 자동완성 후보가 없습니다.",
                "No autocomplete suggestions found.",
            )
            .to_string();
        }
    }

    pub(super) fn prefetch_referenced_table_columns(&self) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        let full_sql = self.editor().text();
        let refs = extract_referenced_tables(&full_sql);
        for tbl_name in refs {
            let already_cached = self.columns_by_table.keys().any(|k| {
                let short = k.rsplit_once('.').map(|(_, t)| t).unwrap_or(k.as_str());
                short.eq_ignore_ascii_case(&tbl_name)
            });
            if already_cached {
                continue;
            }
            // tables_by_schema에서 실제 스키마와 테이블명 찾기
            let mut found: Option<(String, String)> = None;
            for (schema, tables) in &self.tables_by_schema {
                if let Some(t) = tables.iter().find(|t| t.name.eq_ignore_ascii_case(&tbl_name)) {
                    found = Some((schema.clone(), t.name.clone()));
                    break;
                }
            }
            if found.is_none() {
                if let Some(profile) = &self.active_profile {
                    if !profile.username.is_empty() {
                        found = Some((profile.username.clone(), tbl_name.clone()));
                    }
                }
            }
            if let Some((schema, table)) = found {
                let drv = driver.clone();
                let tx = self.async_tx.clone();
                tokio::spawn(async move {
                    if let Ok(detail) = drv.describe_table(&schema, &table).await {
                        let _ = tx.send(AsyncEvent::AutocompleteColumnsLoaded(detail));
                    }
                });
            }
        }
    }

    pub(super) fn refresh_autocomplete(&mut self) {
        let before = self.editor().text_before_cursor();
        let (prefix_len, items) =
            suggest_completions(&before, &self.tables_by_schema, &self.columns_by_table);
        if items.is_empty() {
            self.autocomplete = None;
        } else {
            self.autocomplete = Some(AutocompleteState {
                items,
                selected: 0,
                prefix_len,
            });
        }
    }

    pub(super) fn maybe_live_autocomplete(&mut self, key: KeyEvent) {
        let should_suggest = match key.code {
            KeyCode::Char('.') => true,
            KeyCode::Char(c) => c.is_alphanumeric() || c == '_',
            KeyCode::Backspace => true,
            _ => false,
        };
        if !should_suggest {
            self.autocomplete = None;
            return;
        }
        let before = self.editor().text_before_cursor();
        if before.ends_with('.') {
            self.prefetch_referenced_table_columns();
            self.refresh_autocomplete();
            return;
        }
        let (prefix_len, items) =
            suggest_completions(&before, &self.tables_by_schema, &self.columns_by_table);
        if prefix_len == 0 || items.is_empty() {
            self.autocomplete = None;
        } else {
            self.prefetch_referenced_table_columns();
            self.autocomplete = Some(AutocompleteState {
                items,
                selected: 0,
                prefix_len,
            });
        }
    }

    pub fn accept_autocomplete(&mut self) {
        let Some(ac) = self.autocomplete.take() else {
            return;
        };
        if let Some(item) = ac.items.get(ac.selected) {
            self.editor_mut()
                .replace_prefix_before_cursor(ac.prefix_len, &item.label);
            self.save_editor_session();
        }
    }


    pub fn toggle_main_tab(&mut self) {
        self.main_tab = match self.main_tab {
            MainTab::Editor => MainTab::Structure,
            MainTab::Structure => MainTab::Editor,
        };
    }

    pub fn format_editor_sql(&mut self) {
        self.editor_mut().format_sql_or_selection();
        self.save_editor_session();
        self.status_message = tr(
            self.settings.language,
            "SQL 포맷팅을 적용했습니다.",
            "SQL formatted.",
        )
        .to_string();
    }

    pub fn toggle_editor_mode(&mut self) {
        let next = self.settings.editor_mode.toggle();
        self.settings.editor_mode = next;
        for tab in &mut self.editors {
            tab.state.set_mode(next);
        }
        if let Err(e) = self.config_store.save_settings(&self.settings) {
            self.status_message = format!("에디터 모드 저장 실패: {}", e);
        } else {
            self.status_message = format!(
                "에디터 모드를 [{}] 모드로 전환하고 저장했습니다.",
                next.label()
            );
        }
    }

    pub(super) fn test_connection(&mut self, profile: ConnectionProfile) {
        self.is_busy = true;
        self.status_message = format!("{} 연결 테스트 중...", profile.name);
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            let tunnel_res = if !profile.kind.is_file_based() && profile.ssh_enabled {
                crate::ssh::open_tunnel(&profile).await.map(Some)
            } else {
                Ok(None)
            };
            let res = match tunnel_res {
                Ok(tunnel) => {
                    let effective = match &tunnel {
                        Some(t) => crate::ssh::tunneled_profile(&profile, t.local_port),
                        None => profile.clone(),
                    };
                    match connect_driver(&effective).await {
                        Ok(drv) => match drv.ping().await {
                            Ok(()) => Ok(format!(
                                "'{}' ({}) 접속 테스트에 성공했습니다.",
                                profile.name,
                                profile.kind.label()
                            )),
                            Err(e) => Err(format!("연결 후 응답 확인 실패: {:#}", e)),
                        },
                        Err(e) => Err(format!("{:#}", e)),
                    }
                }
                Err(e) => Err(format!("{:#}", e)),
            };
            let _ = tx.send(AsyncEvent::PingResult(res));
        }).abort_handle());
    }

    pub(super) fn connect_profile(&mut self, profile: ConnectionProfile) {
        self.ssh_tunnel = None;
        self.is_busy = true;
        self.status_message = format!("{} 접속 중...", profile.name);
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            let tunnel = if !profile.kind.is_file_based() && profile.ssh_enabled {
                match crate::ssh::open_tunnel(&profile).await {
                    Ok(t) => Some(t),
                    Err(e) => {
                        let _ = tx.send(AsyncEvent::ConnectFailed(format!("{:#}", e)));
                        return;
                    }
                }
            } else {
                None
            };
            let effective = match &tunnel {
                Some(t) => crate::ssh::tunneled_profile(&profile, t.local_port),
                None => profile.clone(),
            };
            match connect_driver(&effective).await {
                Ok(driver) => match driver.list_schemas().await {
                    Ok(schemas) => {
                        let _ = tx.send(AsyncEvent::Connected {
                            profile,
                            driver,
                            schemas,
                            ssh_tunnel: tunnel,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(AsyncEvent::ConnectFailed(format!(
                            "스키마 목록 조회 실패: {:#}",
                            e
                        )));
                    }
                },
                Err(e) => {
                    let _ = tx.send(AsyncEvent::ConnectFailed(format!("{:#}", e)));
                }
            }
        }).abort_handle());
    }

    pub(super) fn load_tables_for_schema(&mut self, schema: String) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        self.is_busy = true;
        self.status_message = format!("{} 스키마의 테이블 목록을 불러오는 중...", schema);
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.list_tables(&schema).await {
                Ok(tables) => {
                    let _ = tx.send(AsyncEvent::TablesLoaded { schema, tables });
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!(
                        "테이블 목록 조회 실패: {:#}",
                        e
                    )));
                }
            }
        }).abort_handle());
    }

    pub fn export_current_table_ddl(&mut self) {
        let Some(detail) = &self.current_table_detail else {
            self.status_message = tr(
                self.settings.language,
                "먼저 탐색기에서 테이블을 선택하세요.",
                "Select a table in Explorer first.",
            )
            .to_string();
            return;
        };
        let schema = detail.schema.clone();
        let table = detail.table.clone();
        let Some(driver) = self.driver.clone() else {
            return;
        };
        self.is_busy = true;
        self.status_message = format!("{}.{} DDL 조회 중...", schema, table);
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.get_table_ddl(&schema, &table).await {
                Ok(ddl) => {
                    let _ = tx.send(AsyncEvent::TableDdlLoaded { table, ddl });
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!(
                        "DDL 조회 실패: {:#}",
                        e
                    )));
                }
            }
        }).abort_handle());
    }

    pub(super) fn load_table_detail(&mut self, schema: String, table: String) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        self.is_busy = true;
        self.status_message = format!("{}.{} 구조 조회 중...", schema, table);
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.describe_table(&schema, &table).await {
                Ok(detail) => {
                    let _ = tx.send(AsyncEvent::TableDetailLoaded(detail));
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!(
                        "테이블 구조 조회 실패: {:#}",
                        e
                    )));
                }
            }
        }).abort_handle());
    }

    pub(super) fn preview_selected_table(&mut self) {
        let Some(ExplorerItem::Table { schema, summary }) =
            self.explorer_items.get(self.explorer_selected).cloned()
        else {
            self.status_message = "탐색기에서 테이블을 먼저 선택하세요.".to_string();
            return;
        };
        let kind = self
            .active_profile
            .as_ref()
            .map(|p| p.kind)
            .unwrap_or(DatabaseKind::Sqlite);
        let base_sql = match kind {
            DatabaseKind::Mysql => format!(
                "SELECT * FROM `{}`.`{}`",
                schema.replace('`', "``"),
                summary.name.replace('`', "``")
            ),
            _ => format!(
                "SELECT * FROM \"{}\".\"{}\"",
                schema.replace('"', "\"\""),
                summary.name.replace('"', "\"\"")
            ),
        };
        self.paged_sql_base = Some(base_sql);
        self.load_result_page(0, false);
    }

    pub(super) fn request_execute_sql(&mut self) {
        self.save_editor_session();
        let sql = self.editor().text();
        self.run_sql_with_guard(sql, "실행할 SQL을 입력하세요.");
    }

    pub(super) fn request_execute_current_line(&mut self) {
        self.save_editor_session();
        let sql = self.editor().current_statement();
        self.run_sql_with_guard(sql, "커서 위치에 실행할 SQL 문장이 없습니다.");
    }

    pub(super) fn run_sql_with_guard(&mut self, sql: String, empty_msg: &str) {
        let stmts = crate::db::split_sql_statements(&sql);
        if stmts.is_empty() {
            self.status_message = empty_msg.to_string();
            return;
        }
        let is_read_only = self
            .active_profile
            .as_ref()
            .map(|p| p.read_only)
            .unwrap_or(false);
        if is_read_only && stmts.iter().any(|s| !is_select_like_query(s)) {
            self.modal = ModalState::Message {
                title: tr(self.settings.language, "읽기 전용 차단", "Read-Only Blocked")
                    .to_string(),
                body: tr(
                    self.settings.language,
                    "읽기 전용(Read-Only) 연결에서는 SELECT 조회만 허용됩니다.",
                    "Read-Only connection: only SELECT queries are allowed.",
                )
                .to_string(),
                is_error: true,
            };
            return;
        }
        if let Some(reason) = is_destructive_query(&sql) {
            self.modal = ModalState::ConfirmDestructive {
                sql,
                reason: reason.to_string(),
            };
            return;
        }
        self.execute_sql_now(&sql);
    }

    pub(super) fn execute_sql_now(&mut self, sql: &str) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        let stmts = crate::db::split_sql_statements(sql);
        if stmts.is_empty() {
            return;
        }
        if let Ok(updated) = self.config_store.append_history(sql, 50) {
            self.history = updated;
        }
        let kind = self
            .active_profile
            .as_ref()
            .map(|p| p.kind)
            .unwrap_or(DatabaseKind::Sqlite);
        let page_size = self.result_page_size;

        if stmts.len() == 1 {
            let single = &stmts[0];
            if let Some(is_commit) = parse_tx_control(single) {
                self.paged_sql_base = None;
                self.result_page = 0;
                self.result_jump_last_row = false;
                self.is_busy = true;
                self.status_message = if is_commit {
                    "COMMIT 실행 중...".to_string()
                } else {
                    "ROLLBACK 실행 중...".to_string()
                };
                let tx = self.async_tx.clone();
                self.busy_abort = Some(
                    tokio::spawn(async move {
                        let start = std::time::Instant::now();
                        let res = if is_commit {
                            driver.commit().await
                        } else {
                            driver.rollback().await
                        };
                        match res {
                            Ok(()) => {
                                let _ = tx.send(AsyncEvent::QueryFinished(
                                    QueryResult::empty_dml(0, start.elapsed().as_millis()),
                                ));
                            }
                            Err(e) => {
                                let _ = tx.send(AsyncEvent::DbError(format!("{:#}", e)));
                            }
                        }
                    })
                    .abort_handle(),
                );
                return;
            }

            if let Some(paged_sql) = build_paged_query(kind, single, 0, page_size) {
                self.paged_sql_base = Some(single.clone());
                self.result_page = 0;
                self.result_jump_last_row = false;
                self.spawn_paged_query(driver, paged_sql, page_size);
            } else {
                self.paged_sql_base = None;
                self.result_page = 0;
                self.result_jump_last_row = false;
                let sql_owned = single.clone();
                self.is_busy = true;
                self.status_message = "SQL 실행 중...".to_string();
                let tx = self.async_tx.clone();
                self.busy_abort = Some(
                    tokio::spawn(async move {
                        match driver.execute_query(&sql_owned).await {
                            Ok(res) => {
                                let _ = tx.send(AsyncEvent::QueryFinished(res));
                            }
                            Err(e) => {
                                let _ = tx.send(AsyncEvent::DbError(format!("{:#}", e)));
                            }
                        }
                    })
                    .abort_handle(),
                );
            }
            return;
        }

        // 여러 문장(; 구분) 순차 실행
        self.paged_sql_base = None;
        self.result_page = 0;
        self.result_jump_last_row = false;
        self.is_busy = true;
        self.status_message = format!("SQL {}개 문장 실행 중...", stmts.len());
        let tx = self.async_tx.clone();
        self.busy_abort = Some(
            tokio::spawn(async move {
                let total_start = std::time::Instant::now();
                let mut total_affected: u64 = 0;
                let mut last_result: Option<QueryResult> = None;

                for (idx, stmt) in stmts.into_iter().enumerate() {
                    let res = match parse_tx_control(&stmt) {
                        Some(true) => driver
                            .commit()
                            .await
                            .map(|()| QueryResult::empty_dml(0, 0)),
                        Some(false) => driver
                            .rollback()
                            .await
                            .map(|()| QueryResult::empty_dml(0, 0)),
                        None => driver.execute_query(&stmt).await,
                    };
                    match res {
                        Ok(r) => {
                            if !r.is_select {
                                total_affected += r.affected_rows;
                            }
                            last_result = Some(r);
                        }
                        Err(e) => {
                            let _ = tx.send(AsyncEvent::DbError(format!(
                                "문장 #{} 실행 오류: {:#}",
                                idx + 1,
                                e
                            )));
                            return;
                        }
                    }
                }

                let mut final_res = last_result.unwrap_or_else(|| QueryResult::empty_dml(0, 0));
                if !final_res.is_select {
                    final_res.affected_rows = total_affected;
                }
                final_res.elapsed_ms = total_start.elapsed().as_millis();
                let _ = tx.send(AsyncEvent::QueryFinished(final_res));
            })
            .abort_handle(),
        );
    }

    pub fn load_result_page(&mut self, page: usize, jump_last_row: bool) {
        let Some(driver) = self.driver.clone() else {
            return;
        };
        let Some(base_sql) = self.paged_sql_base.clone() else {
            return;
        };
        let kind = self
            .active_profile
            .as_ref()
            .map(|p| p.kind)
            .unwrap_or(DatabaseKind::Sqlite);
        let page_size = self.result_page_size;
        let Some(paged_sql) = build_paged_query(kind, &base_sql, page, page_size) else {
            return;
        };
        self.result_page = page;
        self.result_jump_last_row = jump_last_row;
        self.spawn_paged_query(driver, paged_sql, page_size);
    }

    pub(super) fn spawn_paged_query(
        &mut self,
        driver: Arc<dyn DbDriver>,
        paged_sql: String,
        page_size: usize,
    ) {
        self.is_busy = true;
        self.status_message = format!("Page {} 조회 중...", self.result_page + 1);
        let tx = self.async_tx.clone();
        self.busy_abort = Some(tokio::spawn(async move {
            match driver.execute_query(&paged_sql).await {
                Ok(mut res) => {
                    if res.rows.len() > page_size {
                        res.rows.truncate(page_size);
                        res.has_more = true;
                    } else {
                        res.has_more = false;
                    }
                    let _ = tx.send(AsyncEvent::QueryFinished(res));
                }
                Err(e) => {
                    let _ = tx.send(AsyncEvent::DbError(format!("{:#}", e)));
                }
            }
        }).abort_handle());
    }

    pub(super) fn save_sql_file_with_feedback(&mut self, raw_path: &str, sql: &str) {
        match write_sql_to_file(raw_path, sql) {
            Ok(resolved) => {
                let disp = resolved.to_string_lossy().to_string();
                self.modal = ModalState::Message {
                    title: tr(self.settings.language, "SQL 파일 저장 완료", "SQL File Saved")
                        .to_string(),
                    body: format!(
                        "{}: {}",
                        tr(self.settings.language, "저장 경로", "Saved to"),
                        disp
                    ),
                    is_error: false,
                };
                self.status_message = format!("SQL file saved: {}", disp);
            }
            Err(e) => {
                self.modal = ModalState::Message {
                    title: tr(self.settings.language, "SQL 파일 저장 실패", "Save SQL File Failed")
                        .to_string(),
                    body: format!("{:#}", e),
                    is_error: true,
                };
            }
        }
    }

    pub(super) fn export_results(&mut self, path: &str, format: ExportFormat) {
        let Some(res) = &self.query_result else {
            return;
        };
        let result = match format {
            ExportFormat::Csv => export_csv(path, res),
            ExportFormat::Json => export_json(path, res),
        };
        match result {
            Ok(()) => {
                self.modal = ModalState::Message {
                    title: "내보내기 완료".to_string(),
                    body: format!("결과를 '{}' 파일로 저장했습니다.", path),
                    is_error: false,
                };
                self.status_message = format!("파일 저장 완료: {}", path);
            }
            Err(e) => {
                self.modal = ModalState::Message {
                    title: "내보내기 실패".to_string(),
                    body: format!("{:#}", e),
                    is_error: true,
                };
            }
        }
    }
}

fn parse_tx_control(stmt: &str) -> Option<bool> {
    let cleaned = crate::db::strip_leading_comments(stmt)
        .trim()
        .trim_end_matches(';')
        .trim();
    if cleaned.eq_ignore_ascii_case("COMMIT") || cleaned.eq_ignore_ascii_case("COMMIT WORK") {
        Some(true)
    } else if cleaned.eq_ignore_ascii_case("ROLLBACK")
        || cleaned.eq_ignore_ascii_case("ROLLBACK WORK")
    {
        Some(false)
    } else {
        None
    }
}
