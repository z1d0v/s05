//! Binary entrypoint for `session-cli` (wiring only).

mod attach_fs;
mod audio_play;
mod chat_target;
mod cli_account;
mod cli_cmd;
mod cli_extras;
mod cli_listen;
mod clipboard;
mod contact_retry;
mod control;
mod control_dispatch;
mod effects;
mod helper_bridge;
mod keymap;
mod media_effects;
mod notify;
mod profile_effects;
mod runtime;
mod term_graphics;
mod voice;
mod workspace_effects;

use std::io::{self, Write};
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
            let _ = write!(io::stdout(), "{}", decision.message);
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
