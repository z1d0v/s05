//! Command-line parsing, `--version`, `--help`, `help [command]`, and exit
//! codes (`0` success, `1` runtime/store failure, `2` usage error).

pub mod help;

pub use help::{command_help, general_help, LIST_HELP};

/// Package version from Cargo metadata (single source of truth).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Developer credit (fixed).
pub const DEVELOPER: &str = "z1d0v";

/// Standard usage error for missing `send` flags.
pub const SEND_USAGE: &str = "send needs --chat and --text";

/// Standard usage error for empty message text (both `--text` and stdin).
pub const EMPTY_TEXT_USAGE: &str = "Message text cannot be empty.";

/// Exact `--version` output line (including trailing newline) for non-TTY / scripted callers.
pub fn version_line() -> String {
    format!("s05 v{VERSION}, unofficial terminal client for Session, developed by {DEVELOPER}\n")
}

/// Number of terminal rows occupied by the interactive `--version` lockup.
pub const VERSION_BANNER_ROWS: u16 = 4;

/// Display width of the longest right-hand text line in the interactive `--version` lockup.
pub const VERSION_BANNER_RIGHT_WIDTH: usize = 38;

fn version_banner_rows(color: bool) -> [String; 4] {
    if !color {
        return [
            format!("s05 v{VERSION}"),
            "Unofficial terminal client for Session".to_string(),
            String::new(),
            format!("by {DEVELOPER} · github.com/z1d0v/s05"),
        ];
    }
    const RST: &str = "\x1b[0m";
    const DIM: &str = "\x1b[38;2;110;118;129m";
    const MID: &str = "\x1b[38;2;173;186;199m";
    const INK: &str = "\x1b[1;38;2;242;244;247m";
    const GRN: &str = "\x1b[1;38;2;0;247;130m";
    [
        format!("{INK}s05{RST} {GRN}v{VERSION}{RST}"),
        format!("{MID}Unofficial terminal client for Session{RST}"),
        String::new(),
        format!("{DIM}by{RST} {MID}{DEVELOPER}{RST} {DIM}· github.com/z1d0v/s05{RST}"),
    ]
}

/// Interactive terminal `--version` lockup with a 4-row 3-Hop Onion Zero hairline
/// emblem on the left and clean editorial metadata on the right.
pub fn version_banner(color: bool) -> String {
    let rows = version_banner_rows(color);
    if !color {
        return format!(
            "\n  ╭─────  ╮   {}\n  │ ╭─●─╮ │   {}\n  │   ──╯ │{}\n  ╰───────╯   {}\n\n",
            rows[0], rows[1], rows[2], rows[3]
        );
    }
    const RST: &str = "\x1b[0m";
    const DIM: &str = "\x1b[38;2;110;118;129m";
    const MID: &str = "\x1b[38;2;173;186;199m";
    const GRN: &str = "\x1b[1;38;2;0;247;130m";
    format!(
        "\n  {DIM}╭─────  ╮{RST}   {}\n  {DIM}│ {MID}╭─{GRN}●{RST}{MID}─╮{DIM} │{RST}   {}\n  {DIM}│ {MID}  ──╯{DIM} │{RST}{}\n  {DIM}╰───────╯{RST}   {}\n\n",
        rows[0], rows[1], rows[2], rows[3]
    )
}

/// Right-hand editorial rows indented by `gutter_cols` spaces so a Kitty-capable
/// terminal can paint the real 1:1 square `s05-logo.png` cleanly in the left slot.
pub fn version_banner_gutter(gutter_cols: usize, color: bool) -> String {
    let rows = version_banner_rows(color);
    let pad = " ".repeat(gutter_cols);
    format!(
        "{pad}{}\n{pad}{}\n{}\n{pad}{}\n",
        rows[0], rows[1], rows[2], rows[3]
    )
}

const VALUE_FLAGS: &[&str] = &[
    "--store",
    "--theme",
    "--color",
    "--links",
    "--mode",
    "--chat",
    "--text",
    "--file",
    "--name",
    "--photo",
    "--limit",
    "--since",
    "--timeout",
    "--password-file",
    "--phrase-file",
    "--phrase-fd",
];
const BOOL_FLAGS: &[&str] = &[
    "--secure",
    "--version",
    "-V",
    "-v",
    "--help",
    "-h",
    "--no-color",
    "--dump",
    "--once",
    "--password-stdin",
    "--show-phrase",
    "--remove-photo",
    "--unread",
];
const COMMANDS: &[&str] = &[
    "list", "read", "send", "listen", "whoami", "devices", "profile", "create", "link", "help",
    "version",
];
const MODES: &[&str] = &["passphrase", "keyring", "memory"];
const THEMES: &[&str] = &[
    "session", "muted", "adaptive", "system", "terminal", "mono", "light", "solid",
];
const COLORS: &[&str] = &["auto", "ansi", "truecolor", "never"];
const LINKS: &[&str] = &["auto", "on", "off"];

/// Action determined by `classify_argv`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Help,
    Version,
    Error,
    Command,
    Run,
}

/// Parsed CLI decision returned by `classify_argv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliDecision {
    pub action: Action,
    pub exit_code: i32,
    pub message: String,
    pub command: String,
    pub theme: String,
    pub color: String,
    pub no_color: bool,
    pub links: String,
    pub mode: String,
    pub store: String,
    pub chat: String,
    pub text: String,
    pub file: String,
    pub name: String,
    pub photo: String,
    pub remove_photo: bool,
    pub limit: u32,
    pub since: Option<i64>,
    pub unread: bool,
    pub once: bool,
    pub timeout_secs: Option<u64>,
    pub password_stdin: bool,
    pub password_file: String,
    pub phrase_file: String,
    pub phrase_fd: Option<u32>,
    pub show_phrase: bool,
    pub dump: bool,
}

fn fail(message: impl Into<String>) -> CliDecision {
    CliDecision {
        action: Action::Error,
        exit_code: 2,
        message: message.into(),
        command: String::new(),
        theme: String::new(),
        color: "auto".to_string(),
        no_color: false,
        links: "auto".to_string(),
        mode: String::new(),
        store: String::new(),
        chat: String::new(),
        text: String::new(),
        file: String::new(),
        name: String::new(),
        photo: String::new(),
        remove_photo: false,
        limit: 50,
        since: None,
        unread: false,
        once: false,
        timeout_secs: None,
        password_stdin: false,
        password_file: String::new(),
        phrase_file: String::new(),
        phrase_fd: None,
        show_phrase: false,
        dump: false,
    }
}

/// Classify raw command-line arguments (excluding argv[0]).
pub fn classify_argv<S: AsRef<str>>(argv: &[S]) -> CliDecision {
    let args: Vec<&str> = argv.iter().map(AsRef::as_ref).collect();
    let mut commands: Vec<&str> = Vec::new();
    let mut theme = String::new();
    let mut color = "auto".to_string();
    let mut links = "auto".to_string();
    let mut mode = String::new();
    let mut chat = String::new();
    let mut text = String::new();
    let mut text_provided = false;
    let mut file = String::new();
    let mut name = String::new();
    let mut photo = String::new();
    let mut store = String::new();
    let mut password_file = String::new();
    let mut phrase_file = String::new();
    let mut phrase_fd: Option<u32> = None;
    let mut limit: u32 = 50;
    let mut since: Option<i64> = None;
    let mut timeout_secs: Option<u64> = None;
    let help_flag = args.iter().any(|&a| a == "--help" || a == "-h");
    let no_color = args.contains(&"--no-color");
    let dump = args.contains(&"--dump");
    let once = args.contains(&"--once");
    let password_stdin = args.contains(&"--password-stdin");
    let show_phrase = args.contains(&"--show-phrase");
    let remove_photo = args.contains(&"--remove-photo");
    let unread = args.contains(&"--unread");

    let mut index = 0;
    while index < args.len() {
        let item = args[index];
        if VALUE_FLAGS.contains(&item) {
            let Some(&value) = args.get(index + 1) else {
                return fail(format!("{item} needs a value"));
            };
            if value.is_empty() || (item != "--text" && item != "--name" && value.starts_with('-'))
            {
                return fail(format!("{item} needs a value"));
            }
            index += 2;
            match item {
                "--theme" => theme = value.to_string(),
                "--color" => color = value.to_string(),
                "--links" => links = value.to_string(),
                "--mode" => mode = value.to_string(),
                "--chat" => chat = value.to_string(),
                "--text" => {
                    text = value.to_string();
                    text_provided = true;
                }
                "--file" => file = value.to_string(),
                "--name" => name = value.to_string(),
                "--photo" => photo = value.to_string(),
                "--store" => store = value.to_string(),
                "--password-file" => password_file = value.to_string(),
                "--phrase-file" => phrase_file = value.to_string(),
                "--phrase-fd" => match value.parse::<u32>() {
                    Ok(fd) if fd >= 3 => phrase_fd = Some(fd),
                    _ => return fail("--phrase-fd must be a file descriptor number >= 3"),
                },
                "--limit" => match value.parse::<u32>() {
                    Ok(n) if (1..=200).contains(&n) => limit = n,
                    _ => return fail("--limit must be an integer between 1 and 200"),
                },
                "--since" => match value.parse::<i64>() {
                    Ok(n) if n >= 0 => since = Some(n),
                    _ => return fail("--since must be a non-negative message libraryId"),
                },
                "--timeout" => match value.parse::<u64>() {
                    Ok(n) if n >= 1 => timeout_secs = Some(n),
                    _ => return fail("--timeout must be a positive number of seconds"),
                },
                _ => {}
            }
            continue;
        }
        if BOOL_FLAGS.contains(&item) {
            index += 1;
            continue;
        }
        if item.starts_with('-') {
            return fail(format!("Unknown option: {item}"));
        }
        if !COMMANDS.contains(&item) {
            return fail(format!("Unknown command: {item}"));
        }
        commands.push(item);
        index += 1;
    }

    // Handle `help`, `help <cmd>`, `--help`, and `<cmd> --help`.
    let is_help_cmd = commands.first().copied() == Some("help");
    if help_flag || is_help_cmd {
        let target = if is_help_cmd {
            commands.get(1).copied().unwrap_or("")
        } else if commands.len() == 1 {
            commands[0]
        } else {
            ""
        };
        let message = if target.is_empty() || target == "help" || target == "version" {
            general_help()
        } else {
            command_help(target).unwrap_or_else(general_help)
        };
        return CliDecision {
            action: Action::Help,
            exit_code: 0,
            message,
            command: target.to_string(),
            theme,
            color,
            no_color,
            links,
            mode,
            store,
            chat,
            text,
            file,
            name,
            photo,
            remove_photo,
            limit,
            since,
            unread,
            once,
            timeout_secs,
            password_stdin,
            password_file,
            phrase_file,
            phrase_fd,
            show_phrase,
            dump,
        };
    }

    if commands.len() > 1 {
        return fail("Only one command can be used.");
    }

    let command = commands.first().copied().unwrap_or("");
    let version = command == "version"
        || args
            .iter()
            .any(|&a| a == "--version" || a == "-V" || a == "-v");
    if version {
        return CliDecision {
            action: Action::Version,
            exit_code: 0,
            message: version_line(),
            command: String::new(),
            theme,
            color,
            no_color,
            links,
            mode,
            store,
            chat,
            text,
            file,
            name,
            photo,
            remove_photo,
            limit,
            since,
            unread,
            once,
            timeout_secs,
            password_stdin,
            password_file,
            phrase_file,
            phrase_fd,
            show_phrase,
            dump,
        };
    }

    if password_stdin && !password_file.is_empty() {
        return fail("cannot combine --password-stdin and --password-file");
    }
    if !phrase_file.is_empty() && command != "create" {
        return fail("--phrase-file is only valid with create");
    }
    if phrase_fd.is_some() && command != "create" {
        return fail("--phrase-fd is only valid with create");
    }
    if show_phrase && command != "create" {
        return fail("--show-phrase is only valid with create");
    }
    let phrase_modes = usize::from(!phrase_file.is_empty())
        + usize::from(phrase_fd.is_some())
        + usize::from(show_phrase);
    if phrase_modes > 1 {
        return fail("cannot combine --phrase-file, --phrase-fd, and --show-phrase");
    }
    if !store.is_empty() && !std::path::Path::new(&store).is_absolute() {
        return fail("The store path must be absolute.");
    }
    if !theme.is_empty() && !THEMES.contains(&theme.as_str()) {
        return fail("invalid theme");
    }
    if !mode.is_empty() && !MODES.contains(&mode.as_str()) {
        return fail("invalid mode");
    }
    if !COLORS.contains(&color.as_str()) {
        return fail("invalid color");
    }
    if !LINKS.contains(&links.as_str()) {
        return fail("invalid links");
    }

    if !file.is_empty() && command != "send" {
        return fail("--file is only valid with send");
    }
    if (!photo.is_empty() || remove_photo) && command != "profile" {
        return fail("--photo and --remove-photo are only valid with profile");
    }
    if !photo.is_empty() && remove_photo {
        return fail("cannot combine --photo and --remove-photo");
    }
    if unread && command != "list" && command != "read" {
        return fail("--unread is only valid with list or read");
    }
    if command == "read" && chat.is_empty() {
        return fail("read needs --chat");
    }
    if command == "send" {
        if chat.is_empty() || (!text_provided && file.is_empty()) {
            return fail(SEND_USAGE);
        }
        if text_provided && text != "-" && text.trim().is_empty() {
            return fail(EMPTY_TEXT_USAGE);
        }
        if text == "-" && password_stdin {
            return fail("send cannot combine --text - with --password-stdin");
        }
    }
    if command == "create" {
        if name.trim().is_empty() {
            return fail("create needs --name");
        }
        if mode == "memory" {
            return fail("create requires --mode keyring or passphrase");
        }
        if mode == "passphrase" && !password_stdin && password_file.is_empty() {
            return fail("create --mode passphrase requires --password-stdin or --password-file");
        }
    }
    if command == "link" {
        if mode == "memory" {
            return fail("link requires --mode keyring or passphrase");
        }
        if mode == "passphrase" && !password_stdin && password_file.is_empty() {
            return fail("link --mode passphrase requires --password-stdin or --password-file");
        }
    }

    if !command.is_empty() {
        return CliDecision {
            action: Action::Command,
            exit_code: 0,
            message: String::new(),
            command: command.to_string(),
            theme,
            color,
            no_color,
            links,
            mode,
            store,
            chat,
            text,
            file,
            name,
            photo,
            remove_photo,
            limit,
            since,
            unread,
            once,
            timeout_secs,
            password_stdin,
            password_file,
            phrase_file,
            phrase_fd,
            show_phrase,
            dump,
        };
    }

    let effective_no_color = no_color || color == "never";
    CliDecision {
        action: Action::Run,
        exit_code: 0,
        message: String::new(),
        command: String::new(),
        theme,
        color,
        no_color: effective_no_color,
        links,
        mode,
        store,
        chat,
        text,
        file,
        name,
        photo,
        remove_photo,
        limit,
        since,
        unread,
        once,
        timeout_secs,
        password_stdin,
        password_file,
        phrase_file,
        phrase_fd,
        show_phrase,
        dump,
    }
}

/// Strip at most one trailing newline (`\n` or `\r\n`) from stdin message text.
/// Returns `None` if the resulting message is empty or whitespace-only (exits 2).
pub fn normalize_stdin_text(raw: &str) -> Option<String> {
    let trimmed = if let Some(s) = raw.strip_suffix("\r\n") {
        s
    } else if let Some(s) = raw.strip_suffix('\n') {
        s
    } else {
        raw
    };
    if trimmed.trim().is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        classify_argv, general_help, version_banner, version_line, Action, EMPTY_TEXT_USAGE,
        LIST_HELP, SEND_USAGE, VERSION,
    };

    #[test]
    fn version_line_matches_spec() {
        assert_eq!(
            version_line(),
            format!("s05 v{VERSION}, unofficial terminal client for Session, developed by z1d0v\n")
        );
        let d = classify_argv(&["--version"]);
        assert_eq!(d.action, Action::Version);
        assert_eq!(d.exit_code, 0);
        assert_eq!(d.message, version_line());

        let plain = version_banner(false);
        assert!(plain.contains("╭─────  ╮"));
        assert!(plain.contains(&format!("s05 v{VERSION}")));
        assert!(plain.contains("Unofficial terminal client for Session"));
        assert!(!plain.contains('\x1b'));

        let colored = version_banner(true);
        assert!(colored.contains("\x1b[1;38;2;0;247;130m"));
        assert!(colored.contains(&format!("v{VERSION}")));

        let gutter = super::version_banner_gutter(14, false);
        assert_eq!(gutter.lines().count(), 4);
        assert!(gutter.starts_with(&format!("{}s05 v{VERSION}", " ".repeat(14))));
    }

    #[test]
    fn help_command_and_per_command_help_pages_work() {
        let general = classify_argv(&["--help"]);
        assert_eq!(general.action, Action::Help);
        assert_eq!(general.message, general_help());
        assert!(general.message.contains(&format!("s05 v{VERSION}")));

        let help_cmd = classify_argv(&["help"]);
        assert_eq!(help_cmd.action, Action::Help);
        assert_eq!(help_cmd.message, general_help());

        let list = classify_argv(&["list", "--help"]);
        assert_eq!(list.action, Action::Help);
        assert_eq!(list.message, LIST_HELP);

        for cmd in [
            "read", "send", "listen", "whoami", "devices", "profile", "create", "link",
        ] {
            let h1 = classify_argv(&[cmd, "--help"]);
            let h2 = classify_argv(&["help", cmd]);
            assert_eq!(h1.action, Action::Help);
            assert_eq!(h1.message, h2.message);
            assert!(h1.message.contains(&format!("s05 {cmd}")));
            assert!(h1.message.contains("Exit Codes"));
        }
    }

    #[test]
    fn headless_commands_default_to_standard_store_and_validate_flags() {
        for cmd in ["list", "listen", "whoami", "link"] {
            let parsed = classify_argv(&[cmd]);
            assert_eq!(parsed.action, Action::Command);
            assert_eq!(parsed.command, cmd);
            assert!(parsed.store.is_empty());
        }
        let read_ok = classify_argv(&["read", "--chat", "05aa"]);
        assert_eq!(read_ok.action, Action::Command);
        assert!(read_ok.store.is_empty());

        let send_ok = classify_argv(&["send", "--chat", "05aa", "--text", "hi"]);
        assert_eq!(send_ok.action, Action::Command);
        assert!(send_ok.store.is_empty());

        let create_ok = classify_argv(&["create", "--name", "Ada"]);
        assert_eq!(create_ok.action, Action::Command);
        assert!(create_ok.store.is_empty());

        let bad_theme = classify_argv(&["--theme", "bogus"]);
        assert_eq!(bad_theme.action, Action::Error);
        assert_eq!(bad_theme.exit_code, 2);
        assert_eq!(bad_theme.message, "invalid theme");

        let ok_theme = classify_argv(&["--theme", "adaptive"]);
        assert_eq!(ok_theme.action, Action::Run);
        assert_eq!(ok_theme.theme, "adaptive");
    }

    #[test]
    fn send_usage_and_empty_text_errors_are_consistent() {
        let missing_text = classify_argv(&["--store", "/tmp/s", "send", "--chat", "05aa"]);
        assert_eq!(missing_text.action, Action::Error);
        assert_eq!(missing_text.exit_code, 2);
        assert_eq!(missing_text.message, SEND_USAGE);

        let blank_text = classify_argv(&[
            "--store", "/tmp/s", "send", "--chat", "05aa", "--text", "   ",
        ]);
        assert_eq!(blank_text.action, Action::Error);
        assert_eq!(blank_text.exit_code, 2);
        assert_eq!(blank_text.message, EMPTY_TEXT_USAGE);

        let stdin_dash =
            classify_argv(&["--store", "/tmp/s", "send", "--chat", "05aa", "--text", "-"]);
        assert_eq!(stdin_dash.action, Action::Command);
        assert_eq!(stdin_dash.text, "-");

        let send_file = classify_argv(&[
            "--store",
            "/tmp/s",
            "send",
            "--chat",
            "05aa",
            "--file",
            "/tmp/doc.pdf",
        ]);
        assert_eq!(send_file.action, Action::Command);
        assert_eq!(send_file.file, "/tmp/doc.pdf");
        assert!(send_file.text.is_empty());

        let devices = classify_argv(&["devices"]);
        assert_eq!(devices.action, Action::Command);
        assert_eq!(devices.command, "devices");

        let prof = classify_argv(&["profile", "--name", "Ada", "--photo", "/tmp/a.png"]);
        assert_eq!(prof.action, Action::Command);
        assert_eq!(prof.name, "Ada");
        assert_eq!(prof.photo, "/tmp/a.png");

        let conflict = classify_argv(&["profile", "--photo", "/tmp/a.png", "--remove-photo"]);
        assert_eq!(conflict.action, Action::Error);
        assert_eq!(conflict.exit_code, 2);

        let list_unread = classify_argv(&["list", "--unread"]);
        assert_eq!(list_unread.action, Action::Command);
        assert!(list_unread.unread);

        let read_unread = classify_argv(&["read", "--chat", "05aa", "--unread"]);
        assert_eq!(read_unread.action, Action::Command);
        assert!(read_unread.unread);

        let bad_unread = classify_argv(&["whoami", "--unread"]);
        assert_eq!(bad_unread.action, Action::Error);
        assert_eq!(bad_unread.exit_code, 2);
    }

    #[test]
    fn rejects_two_commands_and_unknown_flags() {
        let two = classify_argv(&["list", "read"]);
        assert_eq!(two.action, Action::Error);
        assert_eq!(two.exit_code, 2);

        let bad = classify_argv(&["--bogus"]);
        assert_eq!(bad.action, Action::Error);
        assert_eq!(bad.exit_code, 2);

        let rel = classify_argv(&["--store", "./relative-store"]);
        assert_eq!(rel.action, Action::Error);
        assert_eq!(rel.exit_code, 2);
    }

    #[test]
    fn normalize_stdin_drops_one_trailing_newline_and_rejects_empty() {
        assert_eq!(
            super::normalize_stdin_text("hello world\n"),
            Some("hello world".to_string())
        );
        assert_eq!(
            super::normalize_stdin_text("line1\nline2\r\n"),
            Some("line1\nline2".to_string())
        );
        assert_eq!(
            super::normalize_stdin_text("hi\n\n"),
            Some("hi\n".to_string())
        );
        assert_eq!(super::normalize_stdin_text(""), None);
        assert_eq!(super::normalize_stdin_text("\n"), None);
        assert_eq!(super::normalize_stdin_text("\r\n"), None);
        assert_eq!(super::normalize_stdin_text("   \n"), None);
    }
}
