//! Async `tokio::select!` TUI runtime loop multiplexing:
//! - Terminal input events (dedicated `crossterm` reader thread -> channel),
//! - Push `HelperEvent`s from out-of-process `s05-client` (with backoff restart),
//! - Monotonic + wall-clock tick timer (5s `Unread messages` divider & own-echo dedup),
//! - Non-blocking mode-`0600` Unix control socket (`control.sock`, bound ONLY while
//!   holding `store.lock`) forwarding `list`/`read`/`send` to `s05-client`.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{DisableBracketedPaste, DisableFocusChange};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, LeaveAlternateScreen};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use sc_cli::{CliDecision, VERSION};
use sc_client::live::{next_live_delay_ms, BACKOFF_MIN_MS};
use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_client::retry::ContactRetryKind;
use sc_core::app::{update, InputEvent};
use sc_store::keyring::SecretServiceKeyring;
use sc_ui::graphics::{detect_graphics_protocol, GraphicsProtocol};
use sc_ui::render::render;
use tokio::sync::{mpsc, oneshot};

use crate::cli_listen::{stream_control_listener, ListenEvent};
use crate::contact_retry::ContactRetrySupervisor;
use crate::control::{
    dispatch_live_control, expire_pending_control, fail_all_pending, read_request,
    resolve_pending_control, write_response, ControlRequest, ControlResponse, ControlServer,
    PendingControl,
};
use crate::effects::{resolve_store_dir, EffectOutcome, EffectRunner};
use crate::helper_bridge::{apply_helper_event, HelperSignal};
use crate::keymap::{
    detect_local_tz_offset_secs, spawn_input_reader, wall_epoch_ms, TerminalGuard,
};
use crate::media_effects::MediaRuntime;
use crate::term_graphics::{
    clear_inline_graphic, restore_terminal_theme_bg, sync_inline_graphics, sync_terminal_theme_bg,
    PaintedGraphic,
};
use crate::workspace_effects::{refresh_synced_state, run_dump};

/// Run the interactive TUI (or `--dump` open-mode probe).
pub fn run_tui(decision: &CliDecision) -> i32 {
    if decision.dump {
        let store_dir = resolve_store_dir(decision);
        return run_dump(&store_dir, decision, &SecretServiceKeyring);
    }

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Failed to initialize runtime: {err}");
            return 1;
        }
    };
    rt.block_on(run_tui_async(decision))
}

async fn run_tui_async(decision: &CliDecision) -> i32 {
    let (mut runner, mut state) = match EffectRunner::bootstrap(decision) {
        Ok(pair) => pair,
        Err(msg) => {
            eprintln!("{msg}");
            return 1;
        }
    };

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal_theme_bg();
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(
            stdout,
            crossterm::event::PopKeyboardEnhancementFlags,
            DisableFocusChange,
            DisableBracketedPaste,
            LeaveAlternateScreen
        );
        prev_hook(info);
    }));

    let Ok(_guard) = TerminalGuard::enter() else {
        eprintln!("Failed to initialize terminal.");
        runner.shutdown().await;
        return 1;
    };
    let backend = CrosstermBackend::new(io::stdout());
    let Ok(mut terminal) = Terminal::new(backend) else {
        runner.shutdown().await;
        return 1;
    };

    let local_tz_offset_secs = detect_local_tz_offset_secs();
    if let Some(ws) = state.workspace_mut() {
        ws.tz_offset_secs = local_tz_offset_secs;
    }
    if let Ok(size) = terminal.size() {
        let _ = update(&mut state, InputEvent::Resize(size.width, size.height));
    }
    let _ = update(
        &mut state,
        InputEvent::Tick {
            now_ms: 0,
            wall_epoch_ms: wall_epoch_ms(),
        },
    );

    let stop_flag = Arc::new(AtomicBool::new(false));
    let terminal_focused = Arc::new(AtomicBool::new(true));
    let (term_tx, mut term_rx) = mpsc::channel::<InputEvent>(64);
    let reader_handle = spawn_input_reader(
        Arc::clone(&stop_flag),
        Arc::clone(&terminal_focused),
        term_tx,
    );

    let mut control_server: Option<ControlServer> = if runner.has_open_store() {
        ControlServer::bind(runner.store_dir()).ok()
    } else {
        None
    };
    let (ctrl_tx, mut ctrl_rx) =
        mpsc::channel::<(ControlRequest, oneshot::Sender<ControlResponse>)>(32);
    let (incoming_tx, _) = tokio::sync::broadcast::channel::<ListenEvent>(128);
    let mut pending_control: HashMap<String, PendingControl> = HashMap::new();
    let mut contact_retries = ContactRetrySupervisor::new();
    let mut media = MediaRuntime::new();

    let mut helper_rx: Option<mpsc::Receiver<HelperEvent>> = runner.ensure_live_client();
    let mut helper_ready = false;
    let mut restart_at: Option<tokio::time::Instant> = None;
    let mut sync_refresh_at: Option<tokio::time::Instant> = None;
    let mut backoff_ms: u64 = BACKOFF_MIN_MS;

    let started = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut exit_message: Option<&'static str> = None;
    let graphics_proto = detect_graphics_protocol(
        &std::env::var("TERM").unwrap_or_default(),
        &std::env::var("TERM_PROGRAM").unwrap_or_default(),
        std::env::var("KITTY_WINDOW_ID").is_ok(),
    );
    state.inline_graphics = graphics_proto == GraphicsProtocol::Kitty;
    let mut painted_graphic: Option<PaintedGraphic> = None;
    let mut osc11_dark = false;

    loop {
        if let Some(ws) = state.workspace_mut() {
            ws.tz_offset_secs = local_tz_offset_secs;
        }
        sync_terminal_theme_bg(state.theme, &mut osc11_dark);
        if terminal.draw(|f| render(&state, VERSION, f)).is_err() {
            break;
        }
        let term_area = terminal
            .size()
            .map(|s| Rect::new(0, 0, s.width, s.height))
            .unwrap_or_default();
        sync_inline_graphics(graphics_proto, &state, term_area, &mut painted_graphic);

        if runner.has_open_store() && control_server.is_none() {
            control_server = ControlServer::bind(runner.store_dir()).ok();
        } else if !runner.has_open_store() && control_server.is_some() {
            fail_all_pending(&mut pending_control, "Store was unlinked.");
            control_server = None;
        }

        if helper_rx.is_none() && restart_at.is_none() && state.account().is_some() {
            helper_ready = false;
            if let Some((rx, already_ready)) = runner.take_or_spawn_live_client() {
                helper_rx = Some(rx);
                if already_ready {
                    helper_ready = true;
                    runner.flush_pending_ui_kv().await;
                    let id = runner.next_cmd_id("list");
                    let _ = runner
                        .send_helper(&HelperCommand::ListConversations { id })
                        .await;
                }
            }
        }

        tokio::select! {
                   maybe_input = term_rx.recv() => {
                       let Some(input_event) = maybe_input else {
                           break;
                       };
                       let effects = update(&mut state, input_event);
                       if effects.iter().any(|e| matches!(e, sc_core::app::Effect::UnlinkDevice)) {
                           fail_all_pending(&mut pending_control, "Store is unlinking.");
                           control_server = None;
                           helper_rx = None;
                           helper_ready = false;
                       }
                       if let EffectOutcome::Exit(msg) = runner
                           .execute(&mut contact_retries, &mut media, &mut state, effects)
                           .await
                       {
                           exit_message = msg;
                           break;
                       }
                   }
                   maybe_helper = recv_helper_event(&mut helper_rx) => {
                       match maybe_helper {
                           Some(ev) => {
                               if let Some((read_chat, receipt_ts)) = resolve_pending_control(&mut pending_control, &ev) {
                                   crate::profile_effects::finish_cli_read(&mut runner, &mut state, read_chat, receipt_ts).await;
                               }
                               if let HelperEvent::Incoming(ref msg) = ev {
                                   if !msg.history {
                                       let _ = incoming_tx.send(ListenEvent::Message(Box::new(msg.clone())));
                                   }
                               }
                               if let HelperEvent::Reactions {
                                   ref chat,
                                   library_id,
                                   ref reactions,
                               } = ev
                               {
                                   let _ = incoming_tx.send(ListenEvent::Reaction {
                                       chat: chat.clone(),
                                       library_id,
                                       reactions: reactions.clone(),
                                   });
                               }
                               media.on_helper_event(&mut runner, &mut state, &ev).await;
                               if let HelperEvent::Ready {
                                   proto,
                                   ref session_id,
                                   ref display_name,
                                   ref ui,
                               } = ev
                               {
                                   if proto == sc_client::protocol::PROTOCOL_VERSION {
                                       runner.apply_ready_state(&mut state, session_id, display_name, ui);
                                       media.load_downloads_json(runner.get_ui_kv(crate::audio_play::DOWNLOADED_FILES_KEY));
                                       runner.flush_pending_ui_kv().await;
                                   }
                               }
                               if let HelperEvent::Profile {
                                   ref id,
                                   ref name,
                                   has_photo,
                                   ok,
                                   ..
                               } = ev
                               {
                                   if let (Some(has), Some(ws)) = (has_photo, state.workspace_mut()) {
                                       ws.has_profile_photo = has;
                                   }
                                   if ok != Some(false) {
                                       if name.trim().is_empty() && id.is_none() && ok.is_none() {
        // Local store has a created display name that libsession
        // has not published yet; push it to the network so peers see it.
                                           if let Some(local_name) = state
                                               .account()
                                               .map(|a| a.display_name.trim().to_string())
                                               .filter(|s| !s.is_empty())
                                           {
                                               if helper_ready {
                                                   let cmd_id = runner.next_cmd_id("rename");
                                                   if runner
                                                       .send_helper(&HelperCommand::Rename {
                                                           id: cmd_id,
                                                           name: local_name,
                                                       })
                                                       .await
                                                       .is_err()
                                                   {
                                                       runner.mark_pending_rename();
                                                   }
                                               } else {
                                                   runner.mark_pending_rename();
                                               }
                                           }
                                       } else {
                                           runner.sync_profile_name(&mut state, name);
                                       }
                                   }
                               }
                               let mut follow_up = Vec::new();
                               let mut refresh_list = false;
                               if let HelperEvent::Contact {
                                   ref id,
                                   ok,
                                   approved,
                                   response,
                                   ..
                               } = ev
                               {
                                   let (_, fx) =
                                       contact_retries.on_contact_result(&mut state, id, ok, response);
                                   follow_up = fx;
                                   refresh_list = ok && approved == Some(true);
                               }
                               if let HelperEvent::AccountDeleted { ok, error, .. } = ev {
                                   if crate::profile_effects::finish_account_network_delete(&mut runner, &mut contact_retries, &mut media, &mut state, ok, error).await {
                                       helper_ready = false; helper_rx = None; control_server = None;
                                   }
                                   continue;
                               }
                               let needs_dl_hydrate = matches!(ev, HelperEvent::Messages { ok: true, .. } | HelperEvent::Incoming(_));
                               if matches!(ev, HelperEvent::Incoming(_) | HelperEvent::Convo { .. }) {
                                   sync_refresh_at = Some(tokio::time::Instant::now() + Duration::from_millis(1500));
                               }
                               let signal = apply_helper_event(&mut state, ev, terminal_focused.load(Ordering::Relaxed));
                               if needs_dl_hydrate {
                                   media.hydrate_downloads(&runner, &mut state);
                               }
                               if !follow_up.is_empty() {
                                   let _ = runner
                                       .execute(&mut contact_retries, &mut media, &mut state, follow_up)
                                       .await;
                               }
                               if refresh_list && helper_ready {
                                   let id = runner.next_cmd_id("list");
                                   let _ = runner.send_helper(&HelperCommand::ListConversations { id }).await;
                               }
                               match signal {
                                   HelperSignal::Ready => {
                                       helper_ready = true;
                                       backoff_ms = BACKOFF_MIN_MS;
                                       if let Some(name) = runner.take_pending_rename(&state) {
                                           let id = runner.next_cmd_id("rename");
                                           let _ = runner
                                               .send_helper(&HelperCommand::Rename { id, name })
                                               .await;
                                       }
                                       let id = runner.next_cmd_id("list");
                                       let _ = runner.send_helper(&HelperCommand::ListConversations { id }).await;
                                       if let Some(ws) = state.workspace() {
                                           for (local_id, library_id) in ws.pending_reconcile_ids() {
                                               let _ = runner
                                                   .send_helper(&HelperCommand::Reconcile {
                                                       id: local_id,
                                                       library_id,
                                                   })
                                                   .await;
                                           }
                                       }
                                   }
                                   HelperSignal::SwarmReached => {
                                       if helper_ready {
                                           refresh_synced_state(&mut runner, &state).await;
                                       }
                                       sync_refresh_at = Some(tokio::time::Instant::now() + Duration::from_millis(2500));
                                   }
                                   HelperSignal::AutoOpened {
                                       chat_id,
                                       need_load,
                                       had_unread,
                                   } => {
                                       if need_load {
                                           let id = runner.next_cmd_id("msgs");
                                           let _ = runner
                                               .send_helper(&HelperCommand::GetMessages {
                                                   id,
                                                   who: chat_id.clone(),
                                                   before_id: None,
                                                   limit: 100,
                                               })
                                               .await;
                                       }
                                       if had_unread {
                                           let id = runner.next_cmd_id("read");
                                           let _ = runner
                                               .send_helper(&HelperCommand::MarkRead { id, who: chat_id })
                                               .await;
                                       }
                                   }
                                   HelperSignal::MarkRead(chat_id) => {
                                       let id = runner.next_cmd_id("read");
                                       let _ = runner
                                           .send_helper(&HelperCommand::MarkRead { id, who: chat_id.clone() })
                                           .await;
                                       if let Some(ts) = state.workspace().map(|w| w.collect_read_receipt_timestamps(&chat_id)).filter(|t| !t.is_empty()) {
                                           let _ = runner.send_helper(&HelperCommand::SendReadReceipt { id: None, who: chat_id, timestamps: ts }).await;
                                       }
                                   }
                                   HelperSignal::ProtocolMismatch(_) => {
                                       helper_ready = false;
                                       contact_retries.on_helper_closed(&mut state);
                                       fail_all_pending(&mut pending_control, "Incompatible s05-client protocol version.");
                                       runner.drop_live_client();
                                       helper_rx = None;
                                   }
                                   HelperSignal::Closed => {
                                       helper_ready = false;
                                       contact_retries.on_helper_closed(&mut state);
                                       fail_all_pending(&mut pending_control, "s05-client disconnected before completing request.");
                                       runner.drop_live_client();
                                       helper_rx = None;
                                       restart_at = Some(tokio::time::Instant::now() + Duration::from_millis(backoff_ms));
                                       backoff_ms = next_live_delay_ms(backoff_ms);
                                   }
                                   HelperSignal::None => {}
                               }
                           }
                           None => {
                               helper_ready = false;
                               contact_retries.on_helper_closed(&mut state);
                               fail_all_pending(&mut pending_control, "s05-client disconnected.");
                               runner.drop_live_client();
                               helper_rx = None;
                               if let Some(ws) = state.workspace_mut() {
                                   ws.on_helper_disconnected();
                               }
                               restart_at = Some(tokio::time::Instant::now() + Duration::from_millis(backoff_ms));
                               backoff_ms = next_live_delay_ms(backoff_ms);
                           }
                       }
                   }
                   _ = tick.tick() => {
                       let elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                       let _ = update(
                           &mut state,
                           InputEvent::Tick {
                               now_ms: elapsed_ms,
                               wall_epoch_ms: wall_epoch_ms(),
                           },
                       );
                       expire_pending_control(&mut pending_control);
                       for due in contact_retries.drain_due(helper_ready) {
                           let next_id = runner.next_cmd_id("retry");
                           let cmd = match due.kind {
                               ContactRetryKind::Approve => HelperCommand::Approve {
                                   id: next_id.clone(),
                                   who: due.chat_id.clone(),
                               },
                               ContactRetryKind::Decline => HelperCommand::Hide {
                                   id: next_id.clone(),
                                   who: due.chat_id.clone(),
                                   at: due.at_ms,
                               },
                           };
                           contact_retries.track_existing(next_id.clone(), due.job, due.at_ms);
                           if runner.send_helper(&cmd).await.is_err() {
                               contact_retries.fail_immediately(&mut state, &next_id);
                           }
                       }
                       if sync_refresh_at.is_some_and(|w| tokio::time::Instant::now() >= w) {
                           sync_refresh_at = None;
                           if helper_ready {
                               refresh_synced_state(&mut runner, &state).await;
                           }
                       }
                       if let Some(when) = restart_at {
                           if tokio::time::Instant::now() >= when {
                               restart_at = None;
                               if state.account().is_some() && !runner.has_live_client() {
                                   helper_ready = false;
                                   helper_rx = runner.ensure_live_client();
                               }
                           }
                       }
                   }
                   accepted = accept_control(&control_server) => {
                       if let Ok(mut stream) = accepted {
                           let tx = ctrl_tx.clone();
                           let rx = incoming_tx.subscribe();
                           let self_id = state
                               .account()
                               .map(|a| a.session_id.clone())
                               .unwrap_or_default();
                           tokio::spawn(async move {
                               let Ok(req) = read_request(&mut stream).await else {
                                   return;
                               };
                               if let ControlRequest::Listen { chat } = req {
                                   stream_control_listener(stream, chat, self_id, rx).await;
                                   return;
                               }
                               let (reply_tx, reply_rx) = oneshot::channel();
                               if tx.send((req, reply_tx)).await.is_err() {
                                   return;
                               }
                               if let Ok(resp) = reply_rx.await {
                                   let _ = write_response(&mut stream, &resp).await;
                               }
                           });
                       }
                   }
                   Some((req, reply)) = ctrl_rx.recv() => {
                       dispatch_live_control(
                           &state,
                           &mut runner,
                           helper_ready,
                           &mut pending_control,
                           req,
                           reply,
                       )
                       .await;
                   }
               }
    }

    stop_flag.store(true, Ordering::Relaxed);
    clear_inline_graphic(&mut painted_graphic);
    fail_all_pending(&mut pending_control, "s05 is shutting down.");
    media.shutdown().await;
    drop(control_server);
    runner.shutdown().await;
    drop(_guard);
    let _ = reader_handle.join();
    if let Some(msg) = exit_message {
        println!("{msg}");
    }
    0
}

async fn recv_helper_event(rx: &mut Option<mpsc::Receiver<HelperEvent>>) -> Option<HelperEvent> {
    match rx {
        Some(channel) => channel.recv().await,
        None => std::future::pending().await,
    }
}

async fn accept_control(server: &Option<ControlServer>) -> io::Result<tokio::net::UnixStream> {
    match server {
        Some(srv) => srv.accept().await,
        None => std::future::pending().await,
    }
}
