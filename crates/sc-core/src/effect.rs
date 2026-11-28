//! Side effects emitted by the pure `sc_core::app::update` reducer.

use std::fmt;

use zeroize::Zeroizing;

use crate::app::FilesReturn;
use crate::theme::Theme;

/// Side effects requested by the pure `update` reducer.
#[derive(Clone, PartialEq, Eq)]
pub enum Effect {
    CreatePassphraseStore(Zeroizing<String>),
    CreateKeyringStore,
    UnlockPassphraseStore(Zeroizing<String>),
    CreateAccount {
        display_name: String,
    },
    LinkAccount {
        phrase: Zeroizing<String>,
    },
    SendMessage {
        chat_id: String,
        local_id: String,
        attempt_id: String,
        text: String,
        path: Option<String>,
        voice: bool,
        reply_to: Option<i64>,
    },
    OpenAttachBrowser {
        chat_id: String,
    },
    BrowseDirectory {
        chat_id: String,
        dir: String,
    },
    ResolveAttachPath {
        chat_id: String,
        raw_path: String,
    },
    CompleteAttachPath {
        chat_id: String,
        raw_path: String,
    },
    DownloadAttachment {
        chat_id: String,
        library_id: i64,
        index: usize,
        filename: String,
    },
    FetchImage {
        chat_id: String,
        library_id: i64,
        index: usize,
        title: String,
        return_to_files: Option<FilesReturn>,
    },
    DiscardTempImage {
        path: String,
    },
    PlayAudio {
        chat_id: String,
        library_id: i64,
        index: usize,
        filename: String,
        downloaded_path: Option<String>,
    },
    StartVoiceRecord {
        chat_id: String,
    },
    StopVoiceRecord {
        chat_id: String,
    },
    CancelVoiceRecord,
    LoadMessages {
        chat_id: String,
    },
    SearchMessages {
        query: String,
    },
    MarkRead {
        chat_id: String,
    },
    ApproveRequest {
        chat_id: String,
    },
    DeclineRequest {
        chat_id: String,
    },
    SetBlocked {
        chat_id: String,
        blocked: bool,
        at_ms: i64,
    },
    ForgetContact {
        chat_id: String,
        at_ms: i64,
    },
    SetNickname {
        chat_id: String,
        nickname: String,
    },
    SetPriority {
        chat_id: String,
        priority: i32,
    },
    SetMute {
        chat_id: String,
        until_secs: i64,
    },
    SetExpiry {
        chat_id: String,
        mode: String,
        seconds: i64,
    },
    DeleteMessage {
        chat_id: String,
        library_id: i64,
        everywhere: bool,
    },
    ReactMessage {
        chat_id: String,
        library_id: i64,
        emoji: String,
        remove: bool,
    },
    CopyText {
        text: String,
        label: String,
    },
    StartNewChat {
        session_id: String,
    },
    ResolveOns {
        name: String,
    },
    UpdateProfileName {
        display_name: String,
    },
    RevealRecoveryPhrase,
    CopyRecoveryPhrase {
        phrase: Zeroizing<String>,
    },
    SetAppPassword {
        new_pass: Zeroizing<String>,
    },
    VerifyCurrentPassword {
        current: Zeroizing<String>,
    },
    ChangeAppPassword {
        current: Zeroizing<String>,
        new_pass: Zeroizing<String>,
    },
    RemoveAppPassword {
        current: Zeroizing<String>,
    },
    PersistNotifyPreview(bool),
    PersistTypingIndicators(bool),
    PersistReadReceipts(bool),
    SetProfilePhoto {
        path: String,
    },
    RemoveProfilePhoto,
    FetchLinkedDevices,
    SendTyping {
        chat_id: String,
        typing: bool,
    },
    SendReadReceipt {
        chat_id: String,
        timestamps: Vec<i64>,
    },
    PersistTheme(Theme),
    UnlinkDevice,
    DeleteAccountNetwork,
    LockExit,
    Quit,
}

impl fmt::Debug for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreatePassphraseStore(_) => f.write_str("CreatePassphraseStore([REDACTED])"),
            Self::CreateKeyringStore => f.write_str("CreateKeyringStore"),
            Self::UnlockPassphraseStore(_) => f.write_str("UnlockPassphraseStore([REDACTED])"),
            Self::CreateAccount { display_name } => f
                .debug_struct("CreateAccount")
                .field("display_name", display_name)
                .finish(),
            Self::LinkAccount { .. } => f.write_str("LinkAccount([REDACTED])"),
            Self::SendMessage {
                chat_id,
                local_id,
                attempt_id,
                voice,
                reply_to,
                ..
            } => f
                .debug_struct("SendMessage")
                .field("chat_id", chat_id)
                .field("local_id", local_id)
                .field("attempt_id", attempt_id)
                .field("voice", voice)
                .field("reply_to", reply_to)
                .finish(),
            Self::OpenAttachBrowser { chat_id } => f
                .debug_struct("OpenAttachBrowser")
                .field("chat_id", chat_id)
                .finish(),
            Self::BrowseDirectory { chat_id, dir } => f
                .debug_struct("BrowseDirectory")
                .field("chat_id", chat_id)
                .field("dir", dir)
                .finish(),
            Self::ResolveAttachPath { chat_id, .. } => f
                .debug_struct("ResolveAttachPath")
                .field("chat_id", chat_id)
                .finish(),
            Self::CompleteAttachPath { chat_id, .. } => f
                .debug_struct("CompleteAttachPath")
                .field("chat_id", chat_id)
                .finish(),
            Self::DownloadAttachment {
                chat_id,
                library_id,
                index,
                filename,
            } => f
                .debug_struct("DownloadAttachment")
                .field("chat_id", chat_id)
                .field("library_id", library_id)
                .field("index", index)
                .field("filename", filename)
                .finish(),
            Self::FetchImage {
                chat_id,
                library_id,
                index,
                title,
                ..
            } => f
                .debug_struct("FetchImage")
                .field("chat_id", chat_id)
                .field("library_id", library_id)
                .field("index", index)
                .field("title", title)
                .finish(),
            Self::DiscardTempImage { path } => f
                .debug_struct("DiscardTempImage")
                .field("path", path)
                .finish(),
            Self::PlayAudio {
                chat_id,
                library_id,
                index,
                filename,
                ..
            } => f
                .debug_struct("PlayAudio")
                .field("chat_id", chat_id)
                .field("library_id", library_id)
                .field("index", index)
                .field("filename", filename)
                .finish(),
            Self::StartVoiceRecord { chat_id } => f
                .debug_struct("StartVoiceRecord")
                .field("chat_id", chat_id)
                .finish(),
            Self::StopVoiceRecord { chat_id } => f
                .debug_struct("StopVoiceRecord")
                .field("chat_id", chat_id)
                .finish(),
            Self::CancelVoiceRecord => f.write_str("CancelVoiceRecord"),
            Self::LoadMessages { chat_id } => f
                .debug_struct("LoadMessages")
                .field("chat_id", chat_id)
                .finish(),
            Self::SearchMessages { .. } => f.write_str("SearchMessages([REDACTED])"),
            Self::MarkRead { chat_id } => f
                .debug_struct("MarkRead")
                .field("chat_id", chat_id)
                .finish(),
            Self::ApproveRequest { chat_id } => f
                .debug_struct("ApproveRequest")
                .field("chat_id", chat_id)
                .finish(),
            Self::DeclineRequest { chat_id } => f
                .debug_struct("DeclineRequest")
                .field("chat_id", chat_id)
                .finish(),
            Self::SetBlocked {
                chat_id, blocked, ..
            } => f
                .debug_struct("SetBlocked")
                .field("chat_id", chat_id)
                .field("blocked", blocked)
                .finish(),
            Self::ForgetContact { chat_id, .. } => f
                .debug_struct("ForgetContact")
                .field("chat_id", chat_id)
                .finish(),
            Self::SetNickname { chat_id, nickname } => f
                .debug_struct("SetNickname")
                .field("chat_id", chat_id)
                .field("nickname", nickname)
                .finish(),
            Self::SetPriority { chat_id, priority } => f
                .debug_struct("SetPriority")
                .field("chat_id", chat_id)
                .field("priority", priority)
                .finish(),
            Self::SetMute {
                chat_id,
                until_secs,
            } => f
                .debug_struct("SetMute")
                .field("chat_id", chat_id)
                .field("until_secs", until_secs)
                .finish(),
            Self::SetExpiry {
                chat_id,
                mode,
                seconds,
            } => f
                .debug_struct("SetExpiry")
                .field("chat_id", chat_id)
                .field("mode", mode)
                .field("seconds", seconds)
                .finish(),
            Self::DeleteMessage {
                chat_id,
                library_id,
                everywhere,
            } => f
                .debug_struct("DeleteMessage")
                .field("chat_id", chat_id)
                .field("library_id", library_id)
                .field("everywhere", everywhere)
                .finish(),
            Self::ReactMessage {
                chat_id,
                library_id,
                emoji,
                remove,
            } => f
                .debug_struct("ReactMessage")
                .field("chat_id", chat_id)
                .field("library_id", library_id)
                .field("emoji", emoji)
                .field("remove", remove)
                .finish(),
            Self::CopyText { label, .. } => {
                f.debug_struct("CopyText").field("label", label).finish()
            }
            Self::StartNewChat { session_id } => f
                .debug_struct("StartNewChat")
                .field("session_id", session_id)
                .finish(),
            Self::ResolveOns { name } => f.debug_struct("ResolveOns").field("name", name).finish(),
            Self::UpdateProfileName { display_name } => f
                .debug_struct("UpdateProfileName")
                .field("display_name", display_name)
                .finish(),
            Self::RevealRecoveryPhrase => f.write_str("RevealRecoveryPhrase"),
            Self::CopyRecoveryPhrase { .. } => f.write_str("CopyRecoveryPhrase([REDACTED])"),
            Self::SetAppPassword { .. } => f.write_str("SetAppPassword([REDACTED])"),
            Self::VerifyCurrentPassword { .. } => f.write_str("VerifyCurrentPassword([REDACTED])"),
            Self::ChangeAppPassword { .. } => f.write_str("ChangeAppPassword([REDACTED])"),
            Self::RemoveAppPassword { .. } => f.write_str("RemoveAppPassword([REDACTED])"),
            Self::PersistNotifyPreview(on) => {
                f.debug_tuple("PersistNotifyPreview").field(on).finish()
            }
            Self::PersistTypingIndicators(on) => {
                f.debug_tuple("PersistTypingIndicators").field(on).finish()
            }
            Self::PersistReadReceipts(on) => {
                f.debug_tuple("PersistReadReceipts").field(on).finish()
            }
            Self::SetProfilePhoto { path } => f
                .debug_struct("SetProfilePhoto")
                .field("path", path)
                .finish(),
            Self::RemoveProfilePhoto => f.write_str("RemoveProfilePhoto"),
            Self::FetchLinkedDevices => f.write_str("FetchLinkedDevices"),
            Self::SendTyping { chat_id, typing } => f
                .debug_struct("SendTyping")
                .field("chat_id", chat_id)
                .field("typing", typing)
                .finish(),
            Self::SendReadReceipt {
                chat_id,
                timestamps,
            } => f
                .debug_struct("SendReadReceipt")
                .field("chat_id", chat_id)
                .field("count", &timestamps.len())
                .finish(),
            Self::PersistTheme(theme) => f.debug_tuple("PersistTheme").field(theme).finish(),
            Self::UnlinkDevice => f.write_str("UnlinkDevice"),
            Self::DeleteAccountNetwork => f.write_str("DeleteAccountNetwork"),
            Self::LockExit => f.write_str("LockExit"),
            Self::Quit => f.write_str("Quit"),
        }
    }
}
