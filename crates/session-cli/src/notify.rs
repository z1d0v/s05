//! Detached desktop notifications honoring preview toggle, mute/block state,
//! Pango markup escaping, and message-request privacy (empty body + fixed title).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sc_client::protocol::WireMessage;
use sc_core::app::AppState;
use sc_core::profile::notification_payload;
use sc_ui::sanitize_display;

const MAX_NOTIFY_BODY_CHARS: usize = 180;

/// Escape XML/Pango markup characters so untrusted message text cannot inject
/// formatting or links into desktop notification daemons (`dunst`, `mako`, etc.).
fn escape_pango(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

/// Pure notification payload ready for `notify-send`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationPayload {
    pub summary: String,
    pub body: String,
    pub avatar_path: Option<PathBuf>,
}

/// Validate a cached contact avatar path before passing it via `image-path`.
fn valid_avatar_file(raw: Option<&str>) -> Option<PathBuf> {
    let text = raw?.trim();
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    let path = PathBuf::from(text);
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let meta = std::fs::symlink_metadata(&path).ok()?;
    meta.file_type().is_file().then_some(path)
}

/// Pure notification decision & payload builder (returns `None` when suppressed).
pub fn build_notification(
    state: &AppState,
    msg: &WireMessage,
    terminal_focused: bool,
) -> Option<NotificationPayload> {
    if msg.mine || msg.history || msg.deleted {
        return None;
    }
    let ws = state.workspace()?;
    let chat_id = if !msg.chat.is_empty() {
        msg.chat.as_str()
    } else {
        msg.from.as_str()
    };
    if !ws.account.session_id.is_empty() && chat_id == ws.account.session_id {
        return None;
    }
    if terminal_focused {
        return None;
    }

    let now_secs = ws.wall_epoch_ms / 1_000;
    let convo = ws.conversations.iter().find(|c| c.id == chat_id);
    if let Some(c) = convo {
        if c.blocked || c.is_muted_at(now_secs) || c.is_note_to_self {
            return None;
        }
    }

    let raw_title = convo
        .map(|c| c.display_title())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if !msg.name.trim().is_empty() {
                msg.name.clone()
            } else {
                sc_core::identity::truncate_account_id(&msg.from)
            }
        });
    let clean_title = sanitize_display(&raw_title);

    let is_request = msg.request || convo.is_some_and(|c| c.is_request);
    let has_media = msg.voice || !msg.files.is_empty();
    let media_label = has_media.then(|| classify_file_notification(msg));
    let trimmed_text = msg.text.trim();
    let text_is_filename = msg
        .files
        .first()
        .is_some_and(|f| !f.name.is_empty() && trimmed_text == f.name.trim());
    let raw_preview = if let Some(label) = media_label {
        if !trimmed_text.is_empty() && !text_is_filename {
            format!("{label}: {trimmed_text}")
        } else {
            label.to_string()
        }
    } else {
        trimmed_text.to_string()
    };
    let clean_preview = truncate_chars(&sanitize_display(&raw_preview), MAX_NOTIFY_BODY_CHARS);

    let (summary, mut body) =
        notification_payload(&clean_title, &clean_preview, is_request, ws.notify_preview);
    if !is_request && !ws.notify_preview {
        if let Some(label) = media_label {
            body = label.to_string();
        }
    }
    let escaped_body = if body.is_empty() {
        body
    } else {
        escape_pango(&body)
    };
    let avatar_path = if !is_request && ws.notify_preview {
        valid_avatar_file(msg.avatar.as_deref())
    } else {
        None
    };
    Some(NotificationPayload {
        summary,
        body: escaped_body,
        avatar_path,
    })
}

fn classify_file_notification(msg: &WireMessage) -> &'static str {
    if msg.voice
        || msg.files.iter().any(|f| {
            f.voice
                || f.name
                    .to_ascii_lowercase()
                    .starts_with("session-voicemessage_")
        })
    {
        return "Voice message received";
    }
    if let Some(file) = msg.files.first() {
        let ct = file
            .content_type
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let name = file.name.to_ascii_lowercase();
        if ct.starts_with("image/")
            || name.ends_with(".png")
            || name.ends_with(".jpg")
            || name.ends_with(".jpeg")
            || name.ends_with(".webp")
            || name.ends_with(".gif")
            || name.ends_with(".avif")
            || name.ends_with(".heic")
            || name.ends_with(".bmp")
        {
            return "Image received";
        }
        if ct.starts_with("video/")
            || name.ends_with(".mp4")
            || name.ends_with(".mkv")
            || name.ends_with(".webm")
            || name.ends_with(".mov")
            || name.ends_with(".avi")
            || name.ends_with(".m4v")
        {
            return "Video file received";
        }
        if ct.starts_with("audio/")
            || name.ends_with(".m4a")
            || name.ends_with(".ogg")
            || name.ends_with(".opus")
            || name.ends_with(".mp3")
            || name.ends_with(".wav")
            || name.ends_with(".flac")
            || name.ends_with(".aac")
        {
            return "Audio file received";
        }
    }
    "File received"
}

/// Decide whether `msg` should trigger a desktop notification and dispatch it off-loop.
pub fn maybe_notify_incoming(state: &AppState, msg: &WireMessage, terminal_focused: bool) {
    if let Some(payload) = build_notification(state, msg, terminal_focused) {
        send_desktop_notification_detached(payload);
    }
}

/// Resolve the notification icon argument for `notify-send`.
///
/// Prefers the themed XDG icon name `"session-cli"` whenever `session-cli.svg`
/// is installed in an icon theme directory (required by daemons like Omarchy
/// Quickshell that reject raw paths in `app_icon`), falling back to the
/// in-tree `assets/session-cli-logo.svg` when running uninstalled.
fn resolve_notification_icon() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Some(found) = resolve_icon_from_exe_dir(dir) {
                return found;
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let user_icon =
            PathBuf::from(home).join(".local/share/icons/hicolor/scalable/apps/session-cli.svg");
        if user_icon.is_file() {
            return "session-cli".to_string();
        }
    }
    if Path::new("/usr/share/icons/hicolor/scalable/apps/session-cli.svg").is_file() {
        return "session-cli".to_string();
    }
    let cwd_dev = PathBuf::from("assets/session-cli-logo.svg");
    if cwd_dev.is_file() {
        return cwd_dev.to_string_lossy().into_owned();
    }
    "session-cli".to_string()
}

fn resolve_icon_from_exe_dir(dir: &Path) -> Option<String> {
    if let Some(prefix) = dir.parent() {
        let installed = prefix.join("share/icons/hicolor/scalable/apps/session-cli.svg");
        if installed.is_file() {
            return Some("session-cli".to_string());
        }
    }
    for ancestor in dir.ancestors().take(4) {
        let dev = ancestor.join("assets/session-cli-logo.svg");
        if dev.is_file() {
            return Some(dev.to_string_lossy().into_owned());
        }
    }
    None
}

fn send_desktop_notification_detached(payload: NotificationPayload) {
    let icon = resolve_notification_icon();
    let _ = std::thread::Builder::new()
        .name("sc-notify".to_string())
        .spawn(move || {
            let mut cmd = Command::new("notify-send");
            cmd.arg("--app-name=session-cli")
                .arg("--icon")
                .arg(&icon)
                .arg("--hint=string:desktop-entry:session-cli");
            if let Some(avatar) = payload.avatar_path {
                let mut hint = std::ffi::OsString::from("string:image-path:");
                hint.push(avatar.as_os_str());
                cmd.arg("--hint").arg(hint);
            }
            cmd.arg("--").arg(&payload.summary);
            if !payload.body.is_empty() {
                cmd.arg(&payload.body);
            }
            let _ = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        });
}

#[cfg(test)]
mod tests {
    use sc_client::protocol::WireMessage;
    use sc_core::app::{AccountInfo, AppMode, AppState};
    use sc_core::theme::Theme;
    use sc_core::workspace::{Conversation, WorkspaceState};

    use super::{build_notification, NotificationPayload};

    fn text_payload(summary: &str, body: &str) -> NotificationPayload {
        NotificationPayload {
            summary: summary.to_string(),
            body: body.to_string(),
            avatar_path: None,
        }
    }

    fn sample_state(convo: Conversation, open_chat: bool, preview: bool) -> AppState {
        let mut ws = WorkspaceState::new(AccountInfo {
            session_id: format!("05{}", "aa".repeat(32)),
            display_name: "Ada".to_string(),
            has_password: false,
        });
        ws.wall_epoch_ms = 1_700_000_000_000;
        ws.notify_preview = preview;
        ws.conversations.push(convo);
        if open_chat {
            ws.active_chat = Some(0);
        }
        AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false)
    }

    fn incoming_msg(from: &str, name: &str, text: &str, request: bool) -> WireMessage {
        WireMessage {
            chat: from.to_string(),
            from: from.to_string(),
            name: name.to_string(),
            text: text.to_string(),
            sent_at: 1_700_000_000_000,
            hash: "h1".to_string(),
            library_id: 1,
            mine: false,
            request,
            history: false,
            deleted: false,
            unsupported: false,
            send_state: None,
            sync_state: None,
            stored: None,
            reply: None,
            reactions: Vec::new(),
            files: Vec::new(),
            voice: false,
            avatar: None,
        }
    }

    #[test]
    fn suppresses_muted_blocked_self_and_active_chat_and_enforces_request_privacy() {
        let peer = format!("05{}", "bb".repeat(32));

        // Suppressed whenever the terminal window has focus (active or background chat).
        let st_open = sample_state(
            Conversation::basic(peer.clone(), "Bee".into(), false),
            true,
            true,
        );
        assert!(
            build_notification(&st_open, &incoming_msg(&peer, "Bee", "hi", false), true).is_none()
        );
        assert_eq!(
            build_notification(&st_open, &incoming_msg(&peer, "Bee", "hi", false), false),
            Some(text_payload("Bee", "hi"))
        );
        let st_bg = sample_state(
            Conversation::basic(peer.clone(), "Bee".into(), false),
            false,
            true,
        );
        assert!(
            build_notification(&st_bg, &incoming_msg(&peer, "Bee", "hi", false), true).is_none()
        );
        assert_eq!(
            build_notification(&st_bg, &incoming_msg(&peer, "Bee", "hi", false), false),
            Some(text_payload("Bee", "hi"))
        );

        // Muted (timed) suppressed even when unfocused.
        let mut muted = Conversation::basic(peer.clone(), "Bee".into(), false);
        muted.mute_until = 1_700_000_999;
        let st_muted = sample_state(muted, false, true);
        assert!(
            build_notification(&st_muted, &incoming_msg(&peer, "Bee", "hi", false), false)
                .is_none()
        );

        // Blocked suppressed even when unfocused.
        let mut blocked = Conversation::basic(peer.clone(), "Bee".into(), false);
        blocked.blocked = true;
        let st_blocked = sample_state(blocked, false, true);
        assert!(
            build_notification(&st_blocked, &incoming_msg(&peer, "Bee", "hi", false), false)
                .is_none()
        );

        // Self account suppressed even without existing convo.
        let self_id = format!("05{}", "aa".repeat(32));
        let st_self = sample_state(
            Conversation::basic(peer.clone(), "Bee".into(), false),
            false,
            true,
        );
        assert!(build_notification(
            &st_self,
            &incoming_msg(&self_id, "Ada", "note", false),
            false
        )
        .is_none());

        // Message request ALWAYS hides sender/body and puts text in non-bold body under "Session".
        let mut req = Conversation::basic(peer.clone(), "Stranger".into(), false);
        req.is_request = true;
        let st_req = sample_state(req, false, true);
        assert_eq!(
            build_notification(
                &st_req,
                &incoming_msg(&peer, "Stranger", "secret", true),
                false
            ),
            Some(text_payload("Session", "New message request"))
        );
    }

    #[test]
    fn escapes_pango_caps_length_and_falls_back_on_control_only_title() {
        let peer = format!("05{}", "cc".repeat(32));
        let st = sample_state(
            Conversation::basic(peer.clone(), "\x1b\x07\x00\x01".into(), false),
            false,
            true,
        );
        let payload = build_notification(
            &st,
            &incoming_msg(&peer, "", "<b>hi & bye</b>", false),
            false,
        );
        assert_eq!(
            payload,
            Some(text_payload("Session", "&lt;b&gt;hi &amp; bye&lt;/b&gt;"))
        );

        let long_text = "a".repeat(250);
        let capped = build_notification(&st, &incoming_msg(&peer, "", &long_text, false), false);
        assert!(capped.is_some_and(|p| p.body.chars().count() == 181 && p.body.ends_with('…')));
    }

    #[test]
    fn attaches_valid_avatar_only_for_non_request_preview_notifications() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("sc-notify-avatar-{nanos}"));
        let avatar = dir.join("avatar.png");
        let symlink = dir.join("link.png");
        assert!(std::fs::create_dir_all(&dir).is_ok());
        assert!(std::fs::write(&avatar, b"\x89PNG\r\n\x1a\n").is_ok());
        let _ = std::os::unix::fs::symlink(&avatar, &symlink);

        let peer = format!("05{}", "ee".repeat(32));
        let st_preview = sample_state(
            Conversation::basic(peer.clone(), "Ada".into(), false),
            false,
            true,
        );
        let st_no_preview = sample_state(
            Conversation::basic(peer.clone(), "Ada".into(), false),
            false,
            false,
        );
        let mut req_convo = Conversation::basic(peer.clone(), "Stranger".into(), false);
        req_convo.is_request = true;
        let st_req = sample_state(req_convo, false, true);

        let mut msg = incoming_msg(&peer, "Ada", "hello", false);
        msg.avatar = Some(avatar.to_string_lossy().into_owned());
        let built = build_notification(&st_preview, &msg, false);
        assert_eq!(
            built.as_ref().and_then(|p| p.avatar_path.as_ref()),
            Some(&avatar)
        );
        // Privacy: hidden when previews are off or for message requests.
        assert_eq!(
            build_notification(&st_no_preview, &msg, false).and_then(|p| p.avatar_path),
            None
        );
        let mut req_msg = msg.clone();
        req_msg.request = true;
        assert_eq!(
            build_notification(&st_req, &req_msg, false).and_then(|p| p.avatar_path),
            None
        );
        // Safety: reject symlinks and relative / traversal paths.
        msg.avatar = Some(symlink.to_string_lossy().into_owned());
        assert_eq!(
            build_notification(&st_preview, &msg, false).and_then(|p| p.avatar_path),
            None
        );
        msg.avatar = Some("../avatar.png".to_string());
        assert_eq!(
            build_notification(&st_preview, &msg, false).and_then(|p| p.avatar_path),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_installed_svg_notification_icon_from_prefix() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("sc-notify-icon-{nanos}"));
        let bin_dir = root.join("bin");
        let icon_path = root.join("share/icons/hicolor/scalable/apps/session-cli.svg");
        assert!(std::fs::create_dir_all(&bin_dir).is_ok());
        if let Some(parent) = icon_path.parent() {
            assert!(std::fs::create_dir_all(parent).is_ok());
        }
        assert!(std::fs::write(&icon_path, b"<svg/>").is_ok());
        assert_eq!(
            super::resolve_icon_from_exe_dir(&bin_dir),
            Some("session-cli".to_string())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn classifies_voice_audio_video_image_and_generic_file_notifications() {
        use sc_client::protocol::WireFile;

        let peer = format!("05{}", "dd".repeat(32));
        let st_preview = sample_state(
            Conversation::basic(peer.clone(), "Ada".into(), false),
            false,
            true,
        );
        let st_no_preview = sample_state(
            Conversation::basic(peer.clone(), "Ada".into(), false),
            false,
            false,
        );
        let file_msg = |name: &str, ct: Option<&str>, voice: bool, text: &str| {
            let mut m = incoming_msg(&peer, "Ada", text, false);
            m.voice = voice;
            m.files = vec![WireFile {
                index: 0,
                name: name.to_string(),
                size: 1234,
                voice,
                content_type: ct.map(ToString::to_string),
            }];
            m
        };

        assert_eq!(
            build_notification(
                &st_preview,
                &file_msg(
                    "Session-VoiceMessage_2026-11-28-163624.mp4",
                    None,
                    false,
                    ""
                ),
                false,
            ),
            Some(text_payload("Ada", "Voice message received"))
        );
        assert_eq!(
            build_notification(&st_preview, &file_msg("song.mp3", None, false, ""), false),
            Some(text_payload("Ada", "Audio file received"))
        );
        assert_eq!(
            build_notification(&st_preview, &file_msg("clip.mp4", None, false, ""), false),
            Some(text_payload("Ada", "Video file received"))
        );
        assert_eq!(
            build_notification(&st_preview, &file_msg("photo.png", None, false, ""), false),
            Some(text_payload("Ada", "Image received"))
        );
        assert_eq!(
            build_notification(&st_preview, &file_msg("report.pdf", None, false, ""), false),
            Some(text_payload("Ada", "File received"))
        );
        assert_eq!(
            build_notification(
                &st_no_preview,
                &file_msg("report.pdf", None, false, "secret caption"),
                false,
            ),
            Some(text_payload("Ada", "File received"))
        );
    }
}
