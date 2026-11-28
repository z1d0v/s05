#include "send-state.hpp"

namespace sc_native {

std::string send_state_name(session::client::SendState state) {
    using session::client::SendState;
    switch (state) {
        case SendState::pending: return "pending";
        case SendState::sending: return "sending";
        case SendState::sent: return "sent";
        case SendState::failed: return "failed";
        case SendState::interrupted: return "interrupted";
        case SendState::uploading: return "uploading";
        case SendState::unsendable: return "unsendable";
    }
    return "unknown";
}

session::core::MessageSendStatus classify_store_response(
        bool ok,
        bool timeout,
        int16_t status_code,
        std::optional<std::string_view> hash) {
    const bool stored = ok && hash && !hash->empty();
    if (stored) {
        return session::core::MessageSendStatus::success;
    }
    const bool rejected = !timeout
            && status_code >= 400
            && status_code < 500
            && status_code != 408
            && status_code != 421
            && status_code != 429;
    return rejected ? session::core::MessageSendStatus::rejected
                    : session::core::MessageSendStatus::network_error;
}

SendStateInput send_state_input_from(const session::client::Message& message, bool is_self) {
    return SendStateInput{
            .outgoing = message.outgoing,
            .is_self = is_self,
            .send_state = message.send_state,
            .sync_send_state = message.sync_send_state,
            .recipient_stored = message.recipient_stored,
            .hash = message.hash,
    };
}

SendClassification classify_message_send(const SendStateInput& input) {
    SendClassification out;
    out.has_hash = input.hash && !input.hash->empty();
    if (input.sync_send_state) {
        out.sync_state = send_state_name(*input.sync_send_state);
        out.sync_done = (out.sync_state == "sent");
    } else {
        out.sync_done = true;
    }
    out.sync_seen = out.has_hash;
    // Note to self has one copy, and it lives on our own swarm. A swarm hash proves
    // the recipient swarm stored it regardless of send_state.
    const bool self_stored = input.outgoing && input.is_self && out.has_hash;
    if (!input.send_state) {
        if (self_stored) {
            out.recipient_confirmed = true;
            out.reported = "sent";
        }
        return out;
    }
    out.raw_state = send_state_name(*input.send_state);
    if (input.recipient_stored) {
        out.recipient_confirmed = *input.recipient_stored;
        out.recipient_rejected = !*input.recipient_stored;
    }
    if (self_stored) {
        out.recipient_confirmed = true;
        out.recipient_rejected = false;
        out.reported = "sent";
    } else if (out.raw_state != "failed") {
        out.reported = out.raw_state;
    } else if (input.recipient_stored) {
        out.reported = *input.recipient_stored ? "sent" : "failed";
    } else {
        out.reported = "unknown";
    }
    return out;
}

std::string reported_recipient_state(const SendStateInput& input) {
    return classify_message_send(input).reported;
}

std::string reported_recipient_state(const session::client::Message& message, bool is_self) {
    return reported_recipient_state(send_state_input_from(message, is_self));
}

void annotate_incoming_send_state(nlohmann::json& frame, const SendStateInput& input) {
    if (!input.outgoing) {
        return;
    }
    const auto info = classify_message_send(input);
    if (input.send_state || info.recipient_confirmed) {
        frame["sendState"] = info.reported == "sent" ? "sent" : info.raw_state;
        if (info.recipient_confirmed || (info.raw_state == "failed" && info.reported == "sent")) {
            frame["stored"] = true;
        } else if (info.raw_state == "failed" && info.reported == "failed") {
            frame["stored"] = false;
        }
    }
    if (input.sync_send_state) {
        frame["syncState"] = info.sync_state;
    }
}

bool accept_incoming_frame(
        std::unordered_set<std::string>& seen,
        std::unordered_set<std::string>& terminal,
        const std::string& hash,
        const std::string& identity,
        const SendStateInput& input,
        bool upload_retrying) {
    const auto info = classify_message_send(input);
    const bool confirmed_sent = input.outgoing
            && (info.recipient_confirmed || (info.raw_state == "sent" && info.sync_done));
    const bool terminal_rejected = input.outgoing
            && !upload_retrying
            && info.raw_state == "failed"
            && info.reported == "failed";
    const bool terminal_outcome = confirmed_sent || terminal_rejected;
    const bool upgrade = terminal_outcome && !identity.empty() && !terminal.count(identity);
    if (upgrade) {
        terminal.insert(identity);
        seen.insert(hash);
        seen.insert(identity);
        return true;
    }
    const bool fresh_hash = seen.insert(hash).second;
    const bool fresh_identity = identity.empty() || seen.insert(identity).second;
    if (!fresh_hash || !fresh_identity) {
        return false;
    }
    if (terminal_outcome && !identity.empty()) {
        terminal.insert(identity);
    }
    return true;
}

nlohmann::json format_finish_send(
        const std::string& id,
        int64_t library_id,
        const std::string& state,
        const std::string& error) {
    nlohmann::json result = {{"e", "send"}, {"id", id}, {"accepted", false}, {"state", state}};
    if (library_id) {
        result["libraryId"] = library_id;
    }
    if (!error.empty()) {
        result["error"] = error;
    }
    if (state == "unknown") {
        result["unknown"] = true;
    } else {
        result["accepted"] = state == "sent";
        result["state"] = state;
        result["unknown"] = state != "sent" && state != "failed" && state != "unsendable";
        if (state == "sent") {
            result["stored"] = true;
        } else if (state == "failed") {
            result["stored"] = false;
        }
    }
    return result;
}

PumpDecision inspect_pump_send(
        const std::string& prev_state,
        const std::optional<SendStateInput>& input) {
    PumpDecision decision;
    decision.next_state = prev_state;
    if (!input) {
        return decision;
    }
    const auto info = classify_message_send(*input);
    decision.recipient_confirmed = info.recipient_confirmed;
    if (input->outgoing && info.recipient_confirmed) {
        decision.next_state = "sent";
        decision.outcome = "sent";
        if (!info.sync_done && !info.sync_seen
                && (info.sync_state == "interrupted" || info.sync_state == "failed")) {
            decision.kick_sync = true;
        }
    } else if (input->outgoing && prev_state != "sent") {
        if (input->send_state && info.raw_state == "sent") {
            decision.next_state = "sent";
        } else if (input->send_state) {
            decision.next_state = info.raw_state;
            if (decision.next_state == "failed") {
                if (info.reported == "sent" || info.reported == "failed") {
                    decision.outcome = info.reported;
                }
            }
        }
    }
    if (input->sync_send_state && !info.sync_done) {
        decision.sync_open = true;
    }
    return decision;
}

ReconcilePlan format_reconcile_result(
        const std::string& id,
        int64_t library_id,
        const std::optional<SendStateInput>& input) {
    ReconcilePlan plan;
    plan.frame = {
            {"e", "send"},
            {"id", id},
            {"accepted", false},
            {"unknown", true},
            {"state", "unknown"},
            {"libraryId", library_id},
    };
    if (!input || !input->outgoing) {
        plan.frame["state"] = "missing";
        plan.frame["unknown"] = true;
        return plan;
    }
    const auto info = classify_message_send(*input);
    if (info.recipient_confirmed) {
        if (!info.sync_done && !info.sync_seen
                && (info.sync_state == "interrupted" || info.sync_state == "failed")) {
            plan.kick_sync = true;
        }
        plan.frame["accepted"] = true;
        plan.frame["unknown"] = false;
        plan.frame["state"] = "sent";
        plan.frame["stored"] = true;
        if (input->hash) {
            plan.frame["hash"] = *input->hash;
        }
    } else if (input->send_state && info.raw_state == "sent") {
        if (!info.sync_done && info.sync_seen) {
            // The sync copy is already on our swarm. Mark it stored. Do not send it again.
            plan.frame["accepted"] = true;
            plan.frame["unknown"] = false;
            plan.frame["state"] = "sent";
            plan.frame["hash"] = *input->hash;
        } else if (!info.sync_done) {
            if (info.sync_state == "interrupted" || info.sync_state == "failed") {
                plan.kick_sync = true;
            }
            plan.frame["state"] = "unknown";
            plan.frame["accepted"] = false;
            plan.frame["unknown"] = true;
        } else {
            plan.frame["accepted"] = true;
            plan.frame["unknown"] = false;
            plan.frame["state"] = "sent";
            if (input->hash) {
                plan.frame["hash"] = *input->hash;
            }
        }
    } else if (input->send_state && info.reported == "failed") {
        plan.frame["state"] = "failed";
        plan.frame["accepted"] = false;
        plan.frame["unknown"] = false;
        plan.frame["stored"] = false;
    } else if (info.has_hash) {
        // Our swarm hash is the sync copy. It is not the recipient store.
        plan.frame["accepted"] = false;
        plan.frame["unknown"] = true;
        plan.frame["state"] = input->send_state ? info.raw_state : "unknown";
        plan.frame["hash"] = *input->hash;
    } else if (input->send_state) {
        // failed and interrupted are not proof the swarm refused the first store.
        // Do not send the message again from here.
        plan.frame["state"] = info.raw_state;
        plan.frame["accepted"] = false;
        plan.frame["unknown"] = true;
    } else {
        plan.frame["state"] = "unknown";
        plan.frame["unknown"] = true;
    }
    return plan;
}

}  // namespace sc_native
