#pragma once

#include <session/client/message.hpp>
#include <session/core/callbacks.hpp>

#include <cstdint>
#include <nlohmann/json.hpp>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_set>

namespace sc_native {

struct SendStateInput {
    bool outgoing = false;
    bool is_self = false;
    std::optional<session::client::SendState> send_state;
    std::optional<session::client::SendState> sync_send_state;
    std::optional<bool> recipient_stored;
    std::optional<std::string> hash;
};

struct SendClassification {
    std::string raw_state;
    std::string reported;
    std::string sync_state;
    bool has_hash = false;
    bool recipient_confirmed = false;
    bool recipient_rejected = false;
    bool sync_done = true;
    bool sync_seen = false;
};

struct PumpDecision {
    std::string next_state;
    std::string outcome = "unknown";
    bool sync_open = false;
    bool recipient_confirmed = false;
    bool kick_sync = false;
};

struct ReconcilePlan {
    nlohmann::json frame;
    bool kick_sync = false;
};

std::string send_state_name(session::client::SendState state);

session::core::MessageSendStatus classify_store_response(
        bool ok,
        bool timeout,
        int16_t status_code,
        std::optional<std::string_view> hash);

SendStateInput send_state_input_from(const session::client::Message& message, bool is_self);

SendClassification classify_message_send(const SendStateInput& input);

std::string reported_recipient_state(const SendStateInput& input);
std::string reported_recipient_state(const session::client::Message& message, bool is_self);

void annotate_incoming_send_state(nlohmann::json& frame, const SendStateInput& input);

bool accept_incoming_frame(
        std::unordered_set<std::string>& seen,
        std::unordered_set<std::string>& terminal,
        const std::string& hash,
        const std::string& identity,
        const SendStateInput& input,
        bool upload_retrying = false);

nlohmann::json format_finish_send(
        const std::string& id,
        int64_t library_id,
        const std::string& state,
        const std::string& error = {});

PumpDecision inspect_pump_send(
        const std::string& prev_state,
        const std::optional<SendStateInput>& input);

ReconcilePlan format_reconcile_result(
        const std::string& id,
        int64_t library_id,
        const std::optional<SendStateInput>& input);

}  // namespace sc_native
