// RDBClient 애플리케이션의 진입점과 터미널 생명주기(Raw Mode 및 패닉 복구)를 관리하는 메인 모듈

use anyhow::Result;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use rdbclient::app::App;
use rdbclient::config::ConfigStore;
use rdbclient::ui;
use std::io;
use std::panic;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<()> {
    rdbclient::updater::cleanup_old_exe();
    let config_store = ConfigStore::default_store()?;

    if std::env::args().len() > 1 {
        let action = rdbclient::cli::parse_args(std::env::args())?;
        return rdbclient::cli::run_cli_with_store(action, &config_store).await;
    }

    let original_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        let _ = restore_terminal();
        original_hook(panic_info);
    }));

    let mut app = App::new(config_store);
    app.start_update_check();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let _ = execute!(
        stdout,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let run_res = run_event_loop(&mut terminal, &mut app).await;

    restore_terminal()?;
    terminal.show_cursor()?;

    run_res
}

async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<()> {
    let mut last_mouse_capture = app.mouse_capture;
    loop {
        app.process_async_events();

        if let Some(info) = app.pending_update.take() {
            let _ = restore_terminal();
            let _ = terminal.show_cursor();
            // 바이너리 교체 후 Linux의 /proc/self/exe는 " (deleted)"가 붙으므로 교체 전에 경로 확보
            let restart_exe = std::env::current_exe().ok();
            println!(
                "Downloading and installing {} ({})...",
                info.version, info.asset_name
            );
            match rdbclient::updater::download_and_install(&info).await {
                Ok(ver) => {
                    println!("Updated to {ver}. Restarting...");
                    exec_restart(restart_exe)?;
                    break;
                }
                Err(e) => {
                    eprintln!("\nUpdate failed: {e:#}");
                    eprint!("Press Enter to return to RDBClient...");
                    let _ = io::Write::flush(&mut io::stderr());
                    let mut line = String::new();
                    let _ = io::stdin().read_line(&mut line);

                    reenter_terminal(app.mouse_capture)?;
                    terminal.clear()?;
                    last_mouse_capture = app.mouse_capture;
                    app.status_message = "Update failed.".to_string();
                }
            }
        }

        if app.mouse_capture != last_mouse_capture {
            if app.mouse_capture {
                let _ = execute!(io::stdout(), EnableMouseCapture);
            } else {
                let _ = execute!(io::stdout(), DisableMouseCapture);
            }
            last_mouse_capture = app.mouse_capture;
        }
        terminal.draw(|f| ui::draw(f, app))?;

        if app.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    app.handle_key(key);
                }
                Event::Mouse(mouse) => {
                    app.handle_mouse(mouse);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn reenter_terminal(mouse_capture: bool) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    if mouse_capture {
        execute!(stdout, EnableMouseCapture)?;
    }
    let _ = execute!(
        stdout,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    Ok(())
}

#[cfg(unix)]
fn clean_exe_path(path: std::path::PathBuf) -> std::path::PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_suffix(" (deleted)") {
        std::path::PathBuf::from(stripped)
    } else {
        path
    }
}

fn exec_restart(restart_exe: Option<std::path::PathBuf>) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let exe = match restart_exe {
            Some(p) => p,
            None => std::env::current_exe()?,
        };
        let exe = clean_exe_path(exe);
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let err = std::process::Command::new(&exe).args(args).exec();
        return Err(anyhow::anyhow!(
            "Failed to restart updated binary ({}): {err}",
            exe.display()
        ));
    }
    #[cfg(not(unix))]
    {
        let _ = restart_exe;
        println!("Please restart RDBClient to use the new version.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn test_clean_exe_path_strips_deleted_suffix() {
        use super::clean_exe_path;
        use std::path::PathBuf;

        assert_eq!(
            clean_exe_path(PathBuf::from("/home/user/.local/bin/rdbclient (deleted)")),
            PathBuf::from("/home/user/.local/bin/rdbclient")
        );
        assert_eq!(
            clean_exe_path(PathBuf::from("/usr/local/bin/rdbclient")),
            PathBuf::from("/usr/local/bin/rdbclient")
        );
    }
}

fn restore_terminal() -> Result<()> {
    let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    disable_raw_mode()?;
    execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen)?;
    Ok(())
}
