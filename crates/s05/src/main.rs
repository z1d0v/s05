//! Binary entrypoint for `s05` (wiring only).

mod attach_fs;
mod audio_play;
mod chat_target;
mod cli_account;
mod cli_cmd;
mod cli_extras;
mod cli_listen;
mod cli_media;
mod clipboard;
mod contact_retry;
mod control;
mod control_dispatch;
mod control_resolve;
mod effects;
mod helper_bootstrap;
mod helper_bridge;
mod keymap;
mod listen_events;
mod media_effects;
mod notify;
mod profile_effects;
mod runtime;
mod term_graphics;
mod voice;
mod workspace_effects;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use sc_cli::{classify_argv, Action};

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let decision = classify_argv(&argv);
    match decision.action {
        Action::Help => {
            let _ = writeln!(io::stdout(), "{}", decision.message);
            ExitCode::SUCCESS
        }
        Action::Version => {
            let mut out = io::stdout();
            if out.is_terminal() {
                let no_color = decision.no_color
                    || decision.color == "never"
                    || std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
                term_graphics::write_version_banner(&mut out, !no_color);
            } else {
                let _ = write!(out, "{}", decision.message);
            }
            ExitCode::SUCCESS
        }
        Action::Error => {
            let _ = writeln!(io::stderr(), "{}", decision.message);
            ExitCode::from(decision.exit_code as u8)
        }
        Action::Command => ExitCode::from(cli_cmd::run_command(&decision) as u8),
        Action::Run => ExitCode::from(runtime::run_tui(&decision) as u8),
    }
}
