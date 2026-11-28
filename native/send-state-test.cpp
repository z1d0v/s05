#include "send-state.hpp"

#include <cstdlib>
#include <iostream>
#include <string>
#include <unordered_set>

using session::client::SendState;
using session::core::MessageSendStatus;
using namespace sc_native;

namespace {

void check(bool cond, const char* msg) {
    if (!cond) {
        std::cerr << "FAIL: " << msg << "\n";
        std::exit(1);
    }
}

void test_2xx_with_hash() {
    check(classify_store_response(true, false, 200, "hash-200") == MessageSendStatus::success,
          "200 with hash must be success");
    check(classify_store_response(true, false, 201, "hash-201") == MessageSendStatus::success,
          "201 with hash must be success");

    SendStateInput in;
    in.outgoing = true;
    in.send_state = SendState::sent;
    in.recipient_stored = true;
    in.hash = "hash-200";
    auto cls = classify_message_send(in);
    check(cls.recipient_confirmed, "2xx+hash recipient_confirmed");
    check(cls.reported == "sent", "2xx+hash reported sent");

    auto rec = format_reconcile_result("r1", 10, in);
    check(rec.frame["accepted"] == true, "reconcile accepted");
    check(rec.frame["stored"] == true, "reconcile stored");
    check(rec.frame["state"] == "sent", "reconcile state sent");
    check(rec.frame["unknown"] == false, "reconcile unknown false");
    check(rec.frame["hash"] == "hash-200", "reconcile hash");
    std::cout << "ok 2xx_with_hash\n";
}

void test_2xx_without_hash() {
    check(classify_store_response(true, false, 200, std::nullopt) == MessageSendStatus::network_error,
          "200 without hash must be network_error");
    check(classify_store_response(true, false, 200, "") == MessageSendStatus::network_error,
          "200 with empty hash must be network_error");
    check(classify_store_response(true, false, 204, std::nullopt) == MessageSendStatus::network_error,
          "204 without hash must be network_error");
    std::cout << "ok 2xx_without_hash\n";
}

void test_4xx_rejection() {
    for (int16_t code : {int16_t{400}, int16_t{401}, int16_t{403}, int16_t{406}, int16_t{413}, int16_t{422}}) {
        check(classify_store_response(false, false, code, std::nullopt) == MessageSendStatus::rejected,
              "4xx non-ambiguous must be rejected");
        check(classify_store_response(false, true, code, std::nullopt) == MessageSendStatus::network_error,
              "4xx with timeout must stay network_error");
    }

    SendStateInput in;
    in.outgoing = true;
    in.send_state = SendState::failed;
    in.recipient_stored = false;
    auto cls = classify_message_send(in);
    check(cls.recipient_rejected, "4xx rejected flag");
    check(!cls.recipient_confirmed, "4xx not confirmed");
    check(cls.reported == "failed", "4xx reported failed");

    auto rec = format_reconcile_result("r-rej", 11, in);
    check(rec.frame["accepted"] == false, "reconcile rejected accepted=false");
    check(rec.frame["stored"] == false, "reconcile rejected stored=false");
    check(rec.frame["state"] == "failed", "reconcile rejected state=failed");
    check(rec.frame["unknown"] == false, "reconcile rejected unknown=false");

    auto pump = inspect_pump_send("sending", in);
    check(pump.outcome == "failed", "pump rejected outcome=failed");
    std::cout << "ok 4xx_rejection\n";
}

void test_408_421_429_5xx_ambiguous() {
    for (int16_t code : {int16_t{0}, int16_t{408}, int16_t{421}, int16_t{429}, int16_t{500}, int16_t{502}, int16_t{503}, int16_t{504}}) {
        check(classify_store_response(false, false, code, std::nullopt) == MessageSendStatus::network_error,
              "ambiguous/network status must stay network_error");
    }

    SendStateInput in;
    in.outgoing = true;
    in.send_state = SendState::failed;
    auto cls = classify_message_send(in);
    check(!cls.recipient_confirmed && !cls.recipient_rejected, "ambiguous neither confirmed nor rejected");
    check(cls.reported == "unknown", "ambiguous reported unknown");

    auto rec = format_reconcile_result("r-amb", 12, in);
    check(rec.frame["accepted"] == false, "reconcile ambiguous accepted=false");
    check(rec.frame["unknown"] == true, "reconcile ambiguous unknown=true");
    check(!rec.frame.contains("stored"), "reconcile ambiguous omits stored");
    std::cout << "ok 408_421_429_5xx_ambiguous\n";
}

void test_sync_copy_only() {
    // Non-self outgoing with recipient store failed/ambiguous and sync copy stored on our swarm:
    // our swarm hash is ONLY the sync copy, never proof the recipient swarm stored it.
    SendStateInput in;
    in.outgoing = true;
    in.is_self = false;
    in.send_state = SendState::failed;
    in.sync_send_state = SendState::sent;
    in.hash = "sync-only-hash";
    auto cls = classify_message_send(in);
    check(!cls.recipient_confirmed, "sync-copy-only must not confirm recipient");
    check(cls.reported == "unknown", "sync-copy-only reported unknown");

    auto rec = format_reconcile_result("r-sync", 13, in);
    check(rec.frame["accepted"] == false, "sync-copy-only reconcile accepted=false");
    check(rec.frame["unknown"] == true, "sync-copy-only reconcile unknown=true");

    auto pump = inspect_pump_send("sending", in);
    check(pump.outcome == "unknown", "sync-copy-only pump outcome=unknown");

    // Note to self has only one copy (our swarm), so hash confirms it.
    in.is_self = true;
    auto self_cls = classify_message_send(in);
    check(self_cls.recipient_confirmed, "self-chat hash confirms recipient");
    check(self_cls.reported == "sent", "self-chat reported sent");
    std::cout << "ok sync_copy_only\n";
}

void test_recipient_stored_stalled_sync() {
    SendStateInput in;
    in.outgoing = true;
    in.is_self = false;
    in.send_state = SendState::sent;
    in.sync_send_state = SendState::failed;
    in.recipient_stored = true;

    auto rec = format_reconcile_result("r-stalled", 14, in);
    check(rec.frame["accepted"] == true, "stalled sync reconcile accepted=true");
    check(rec.frame["stored"] == true, "stalled sync reconcile stored=true");
    check(rec.frame["state"] == "sent", "stalled sync reconcile state=sent");
    check(rec.frame["unknown"] == false, "stalled sync reconcile unknown=false");
    check(rec.kick_sync == true, "stalled sync reconcile kicks sync");

    auto pump = inspect_pump_send("sending", in);
    check(pump.outcome == "sent", "stalled sync pump completes sent immediately");
    check(pump.kick_sync == true, "stalled sync pump kicks sync");
    std::cout << "ok recipient_stored_stalled_sync\n";
}

void test_print_incoming_upgrade() {
    std::unordered_set<std::string> seen;
    std::unordered_set<std::string> terminal;

    // Case A: initial unknown frame -> duplicate dropped -> one-time upgrade to stored:true -> duplicate dropped.
    SendStateInput unk;
    unk.outgoing = true;
    unk.send_state = SendState::failed;
    check(accept_incoming_frame(seen, terminal, "h-a", "id-a", unk, false), "first unknown frame accepted");
    check(!accept_incoming_frame(seen, terminal, "h-a", "id-a", unk, false), "duplicate unknown dropped");

    SendStateInput stored;
    stored.outgoing = true;
    stored.send_state = SendState::sent;
    stored.recipient_stored = true;
    stored.hash = "h-a";
    check(accept_incoming_frame(seen, terminal, "h-a", "id-a", stored, false), "upgrade to stored:true accepted");
    nlohmann::json frame_a = nlohmann::json::object();
    annotate_incoming_send_state(frame_a, stored);
    check(frame_a["sendState"] == "sent" && frame_a["stored"] == true, "annotated stored:true");
    check(!accept_incoming_frame(seen, terminal, "h-a", "id-a", stored, false), "second stored:true dropped");

    // Case B: initial unknown -> blocked while upload_retrying -> terminal stored:false accepted once -> duplicate dropped.
    check(accept_incoming_frame(seen, terminal, "", "id-b", unk, false), "first unknown b accepted");

    SendStateInput rej;
    rej.outgoing = true;
    rej.send_state = SendState::failed;
    rej.recipient_stored = false;
    check(!accept_incoming_frame(seen, terminal, "", "id-b", rej, true), "upload retry blocks premature stored:false");
    check(accept_incoming_frame(seen, terminal, "", "id-b", rej, false), "terminal stored:false accepted when not retrying");
    nlohmann::json frame_b = nlohmann::json::object();
    annotate_incoming_send_state(frame_b, rej);
    check(frame_b["sendState"] == "failed" && frame_b["stored"] == false, "annotated stored:false");
    check(!accept_incoming_frame(seen, terminal, "", "id-b", rej, false), "duplicate terminal stored:false dropped");
    std::cout << "ok print_incoming_upgrade\n";
}

void test_enum_rejected_appended() {
    check(static_cast<int>(MessageSendStatus::rejected) > static_cast<int>(MessageSendStatus::encrypt_failed),
          "MessageSendStatus::rejected must be appended after encrypt_failed");
    std::cout << "ok enum_rejected_appended\n";
}

void test_self_send_own_swarm_stored() {
    // Note to Self has only one swarm (our own). Once our own swarm returns a hash
    // for the outgoing self-send, the recipient swarm has stored it regardless of
    // whether send_state is pending, sending, interrupted, failed, sent, or absent.
    const std::optional<SendState> states[] = {
            SendState::pending,
            SendState::sending,
            SendState::interrupted,
            SendState::failed,
            SendState::sent,
            std::nullopt,
    };
    for (const auto st : states) {
        SendStateInput in;
        in.outgoing = true;
        in.is_self = true;
        in.send_state = st;
        in.sync_send_state = SendState::sent;
        in.hash = "self-swarm-hash";

        auto cls = classify_message_send(in);
        check(cls.recipient_confirmed, "self-send with own-swarm hash must confirm recipient");
        check(!cls.recipient_rejected, "self-send with own-swarm hash must not be rejected");
        check(cls.reported == "sent", "self-send with own-swarm hash must report sent");

        auto pump = inspect_pump_send("sending", in);
        check(pump.next_state == "sent", "self-send pump next_state must become sent");
        check(pump.outcome == "sent", "self-send pump outcome must be sent");
        check(pump.recipient_confirmed, "self-send pump recipient_confirmed must be true");
        check(!pump.kick_sync, "self-send must not kick separate sync copy");

        auto rec = format_reconcile_result("r-self", 20, in);
        check(rec.frame["accepted"] == true, "self-send reconcile accepted=true");
        check(rec.frame["stored"] == true, "self-send reconcile stored=true");
        check(rec.frame["state"] == "sent", "self-send reconcile state=sent");
        check(rec.frame["unknown"] == false, "self-send reconcile unknown=false");
        check(rec.frame["hash"] == "self-swarm-hash", "self-send reconcile hash");
        check(!rec.kick_sync, "self-send reconcile must not kick sync");

        nlohmann::json frame = nlohmann::json::object();
        annotate_incoming_send_state(frame, in);
        check(frame["sendState"] == "sent", "self-send incoming sendState=sent");
        check(frame["stored"] == true, "self-send incoming stored=true");
    }

    // Upgrading an earlier unconfirmed self-send frame once the own-swarm hash arrives.
    std::unordered_set<std::string> seen;
    std::unordered_set<std::string> terminal;
    SendStateInput before;
    before.outgoing = true;
    before.is_self = true;
    before.send_state = SendState::sending;
    check(accept_incoming_frame(seen, terminal, "id-20", "self|20", before, false),
          "initial unconfirmed self-send frame accepted");

    SendStateInput after = before;
    after.sync_send_state = SendState::sent;
    after.hash = "self-swarm-hash";
    check(accept_incoming_frame(seen, terminal, "self-swarm-hash", "self|20", after, false),
          "self-send with own-swarm hash upgrades to terminal sent");
    check(!accept_incoming_frame(seen, terminal, "self-swarm-hash", "self|20", after, false),
          "duplicate confirmed self-send frame dropped");

    // Guardrail 1: self-send with NO own-swarm hash and ambiguous failure stays unknown.
    SendStateInput no_hash;
    no_hash.outgoing = true;
    no_hash.is_self = true;
    no_hash.send_state = SendState::failed;
    auto no_hash_cls = classify_message_send(no_hash);
    check(!no_hash_cls.recipient_confirmed, "self-send without hash must not confirm");
    check(no_hash_cls.reported == "unknown", "self-send without hash stays unknown");

    // Guardrail 2: non-self DM with own-swarm hash while send_state is sending/interrupted
    // must NOT confirm recipient (our own swarm hash is only the sync copy).
    for (const auto st : {SendState::sending, SendState::interrupted}) {
        SendStateInput dm;
        dm.outgoing = true;
        dm.is_self = false;
        dm.send_state = st;
        dm.sync_send_state = SendState::sent;
        dm.hash = "sync-copy-hash";
        auto dm_cls = classify_message_send(dm);
        check(!dm_cls.recipient_confirmed, "non-self sync hash must not confirm recipient");
        auto dm_rec = format_reconcile_result("r-dm", 21, dm);
        check(dm_rec.frame["accepted"] == false, "non-self sync hash reconcile accepted=false");
        check(dm_rec.frame["unknown"] == true, "non-self sync hash reconcile unknown=true");
        auto dm_pump = inspect_pump_send("sending", dm);
        check(dm_pump.next_state != "sent", "non-self sync hash pump must not complete sent");
    }

    std::cout << "ok self_send_own_swarm_stored\n";
}

}  // namespace

int main() {
    test_2xx_with_hash();
    test_2xx_without_hash();
    test_4xx_rejection();
    test_408_421_429_5xx_ambiguous();
    test_sync_copy_only();
    test_recipient_stored_stalled_sync();
    test_print_incoming_upgrade();
    test_enum_rejected_appended();
    test_self_send_own_swarm_stored();
    return 0;
}
