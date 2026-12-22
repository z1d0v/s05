// Out-of-process libsession helper spawned by s05 over stdio pipes + fd 3.
// The independent 32-byte database encryption key arrives strictly on
// S05_CLIENT_KEY_FD (fd 3). An existing 16-byte recovery seed is passed only
// once on restore via S05_CLIENT_RESTORE_SEED_FD (fd 4) and never stored
// outside libsession's ChaCha20-encrypted client.sqlite.
// This binary does not read argv secrets or a keyring.
#include "send-state.hpp"
#include <fcntl.h>
#include <session/attachments.hpp>
#include <session/client.hpp>
#include <session/client/error_codes.hpp>
#include <session/clock.hpp>
#include <session/config/contacts.hpp>
#include <session/config/user_profile.hpp>
#include <session/hash.hpp>
#include <session/image/content_types.hpp>
#include <session/network/backends/session_file_server.hpp>
#include <session/network/network_config.hpp>
#include <session/network/network_opt.hpp>
#include <session/network/session_network.hpp>
#include <session/session_encrypt.hpp>
#include <session/sqlite.hpp>
#include <oxenc/base64.h>
#include <oxenc/hex.h>
#include <SessionProtos.pb.h>

#include <SQLiteCpp/Exception.h>
#include <sodium.h>

#include <exception>

#include <algorithm>
#include <atomic>
#include <array>
#include <charconv>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <memory>
#include <mutex>
#include <nlohmann/json.hpp>
#include <poll.h>
#include <csignal>
#include <cctype>
#include <span>
#include <sstream>
#include <sys/stat.h>
#include <string>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <unistd.h>
#include <vector>

namespace fs = std::filesystem;
using namespace std::chrono_literals;

namespace {

const char* kBackend = "client-82766279a7599ee7f818ff268a14edc451a17009";
const std::string kDomain = "s05 client db v1";
constexpr int kProtoVersion = 1;
constexpr std::size_t kMaxFrameBytes = 64 * 1024;
constexpr std::size_t kMaxFinishedEntries = 1024;

std::string validate_ons_name(std::string_view raw) {
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.front()))) {
        raw.remove_prefix(1);
    }
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.back()))) {
        raw.remove_suffix(1);
    }
    if (raw.empty() || raw.size() > 64) {
        return {};
    }
    std::string out;
    out.reserve(raw.size());
    for (std::size_t i = 0; i < raw.size(); ++i) {
        const unsigned char ch = static_cast<unsigned char>(raw[i]);
        const char lower = static_cast<char>(std::tolower(ch));
        const bool alnum = (lower >= 'a' && lower <= 'z') || (lower >= '0' && lower <= '9');
        const bool sep = lower == '-' || lower == '_';
        if (!alnum && !sep) {
            return {};
        }
        if (sep && (i == 0 || i + 1 == raw.size())) {
            return {};
        }
        out.push_back(lower);
    }
    return out;
}

bool decode_hex_bytes(std::string_view hex, std::vector<std::byte>& out) {
    if (hex.empty() || (hex.size() % 2) != 0 || !oxenc::is_hex(hex)) {
        return false;
    }
    std::string raw = oxenc::from_hex(hex);
    out.resize(raw.size());
    std::memcpy(out.data(), raw.data(), raw.size());
    return true;
}

bool parse_and_decrypt_ons(
        const std::string& lower_name,
        const std::string& body,
        std::string& session_id_out,
        std::string& error_out) {
    try {
        const auto parsed = nlohmann::json::parse(body);
        const auto& res = parsed.contains("result") && parsed["result"].is_object()
                ? parsed["result"]
                : parsed;
        if (!res.contains("encrypted_value") || !res["encrypted_value"].is_string()) {
            error_out = "Session Username not found.";
            return false;
        }
        const std::string enc_hex = res["encrypted_value"].get<std::string>();
        if (enc_hex.empty()) {
            error_out = "Session Username not found.";
            return false;
        }
        std::vector<std::byte> ct;
        if (!decode_hex_bytes(enc_hex, ct)) {
            error_out = "Invalid ONS response.";
            return false;
        }
        std::optional<std::array<std::byte, 24>> nonce_arr;
        std::optional<std::span<const std::byte, 24>> nonce_span;
        if (res.contains("nonce") && res["nonce"].is_string()) {
            const std::string nonce_hex = res["nonce"].get<std::string>();
            if (!nonce_hex.empty()) {
                std::vector<std::byte> nb;
                if (!decode_hex_bytes(nonce_hex, nb) || nb.size() != 24) {
                    error_out = "Invalid ONS nonce.";
                    return false;
                }
                nonce_arr.emplace();
                std::memcpy(nonce_arr->data(), nb.data(), 24);
                nonce_span = std::span<const std::byte, 24>{*nonce_arr};
            }
        }
        std::string resolved = session::decrypt_ons_response(lower_name, ct, nonce_span);
        std::transform(resolved.begin(), resolved.end(), resolved.begin(), [](unsigned char c) {
            return static_cast<char>(std::tolower(c));
        });
        if (resolved.size() != 66 || resolved.rfind("05", 0) != 0 || !oxenc::is_hex(resolved)) {
            error_out = "Invalid Session Account ID in ONS record.";
            return false;
        }
        session_id_out = std::move(resolved);
        return true;
    } catch (const std::exception&) {
        error_out = "Session Username could not be decrypted.";
        return false;
    }
}

void fail(const std::string& text) {
    std::cerr << "error: " << text << "\n";
    std::exit(1);
}

bool not_a_database(const SQLite::Exception& ex) {
    if (ex.getErrorCode() == 26) {
        return true;
    }
    const std::string message = ex.what();
    return message.find("not a database") != std::string::npos;
}

void move_aside(const fs::path& path) {
    std::error_code error;
    if (!fs::exists(path, error) || error) {
        return;
    }
    fs::path dest = path;
    dest += ".unreadable";
    fs::remove(dest, error);
    fs::rename(path, dest, error);
    if (error) {
        fs::remove(path, error);
    }
}

void replace_unreadable_client_db(const fs::path& db_path) {
    move_aside(db_path);
    move_aside(fs::path{db_path.string() + "-wal"});
    move_aside(fs::path{db_path.string() + "-shm"});
}

std::array<std::byte, 32> read_db_key() {
    const char* fd_text = std::getenv("S05_CLIENT_KEY_FD");
    if (!fd_text || !*fd_text) {
        fail("missing-key-fd");
    }
    int fd = std::atoi(fd_text);
    std::array<std::byte, 32> key{};
    std::size_t got = 0;
    while (got < key.size()) {
        ssize_t n = ::read(fd, key.data() + got, key.size() - got);
        if (n < 0) {
            sodium_memzero(key.data(), key.size());
            fail("key-read");
        }
        if (n == 0) {
            break;
        }
        got += static_cast<std::size_t>(n);
    }
    char extra = 0;
    ssize_t more = ::read(fd, &extra, 1);
    ::close(fd);
    if (got != key.size() || more > 0) {
        sodium_memzero(key.data(), key.size());
        fail("key-length");
    }
    return key;
}

std::optional<std::array<std::byte, 32>> read_optional_restore_seed() {
    const char* fd_text = std::getenv("S05_CLIENT_RESTORE_SEED_FD");
    if (!fd_text || !*fd_text) {
        return std::nullopt;
    }
    int fd = std::atoi(fd_text);
    std::array<std::byte, 16> entropy{};
    std::size_t got = 0;
    while (got < entropy.size()) {
        ssize_t n = ::read(fd, entropy.data() + got, entropy.size() - got);
        if (n < 0) {
            sodium_memzero(entropy.data(), entropy.size());
            fail("seed-read");
        }
        if (n == 0) {
            break;
        }
        got += static_cast<std::size_t>(n);
    }
    char extra = 0;
    ssize_t more = ::read(fd, &extra, 1);
    ::close(fd);
    if (got != entropy.size() || more > 0) {
        sodium_memzero(entropy.data(), entropy.size());
        fail("seed-length");
    }
    std::array<std::byte, 32> seed{};
    std::memcpy(seed.data(), entropy.data(), entropy.size());
    sodium_memzero(entropy.data(), entropy.size());
    return seed;
}

void refuse_plaintext_database(const fs::path& path) {
    std::ifstream in{path, std::ios::binary};
    char header[16] = {};
    in.read(header, sizeof header);
    if (std::string(header, header + 6) == "SQLite") {
        fail("plaintext-database");
    }
}

fs::path network_cache(const fs::path& db_path) {
    if (const char* chosen = std::getenv("S05_CLIENT_CACHE")) {
        if (*chosen) {
            return chosen;
        }
    }
    return db_path.parent_path() / "client-net";
}

void attach_mainnet(session::client::Client& client, const fs::path& cache) {
    namespace opt = session::network::opt;
    fs::create_directories(cache);
    client.core.make_network(session::network::config::Config{
            opt::netid::mainnet(),
            opt::router::onion_requests(),
            opt::cache_directory{cache},
    });
}

// Snapshot of active IPv4 default routes on Linux so switching Wi-Fi, plugging in
// Ethernet, or toggling a VPN resets stale pre-switch QUIC sockets without D-Bus.
std::string linux_default_route_signature() {
#ifdef __linux__
    std::ifstream in("/proc/net/route");
    if (!in) {
        return {};
    }
    std::string line;
    std::getline(in, line);
    std::vector<std::string> defaults;
    while (std::getline(in, line)) {
        std::istringstream iss(line);
        std::string iface;
        std::string dest;
        std::string gateway;
        std::string flags_hex;
        if (!(iss >> iface >> dest >> gateway >> flags_hex)) {
            continue;
        }
        if (dest == "00000000") {
            defaults.push_back(iface + ":" + gateway);
        }
    }
    std::sort(defaults.begin(), defaults.end());
    std::string out;
    for (const auto& entry : defaults) {
        if (!out.empty()) {
            out += ",";
        }
        out += entry;
    }
    return out;
#else
    return {};
#endif
}

std::mutex incoming_mu;
std::unordered_set<std::string> incoming_seen;
std::unordered_set<std::string> incoming_sent;
std::mutex upload_guard_mu;
std::unordered_set<int64_t> active_upload_ids;

bool upload_in_flight(int64_t library_id) {
    std::lock_guard<std::mutex> lock(upload_guard_mu);
    return library_id > 0 && active_upload_ids.count(library_id) > 0;
}
std::mutex request_mu;
std::unordered_set<std::string> request_ids;
std::atomic<bool> requests_dirty{false};
std::atomic<bool> names_dirty{true};

bool known_request(const std::string& sender) {
    std::lock_guard<std::mutex> lock(request_mu);
    return request_ids.count(sender) > 0;
}

void remember_request(const std::string& sender) {
    std::lock_guard<std::mutex> lock(request_mu);
    request_ids.insert(sender);
}

std::mutex cutoff_mu;
std::unordered_map<std::string, int64_t> cutoff_ms;
std::mutex opening_mu;
struct OpeningLine {
    session::client::Message message;
    bool request = false;
};
std::vector<OpeningLine> opening_lines;
std::atomic<bool> opening_done{false};
std::atomic<bool> contacts_read{false};
std::atomic<bool> swarm_ready{false};
std::atomic<int64_t> opening_last_ms{0};
std::atomic<int64_t> swarm_ready_ms{0};
std::atomic<int64_t> opening_closed_ms{0};

int64_t steady_ms() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(
                   std::chrono::steady_clock::now().time_since_epoch())
            .count();
}

void note_cutoff(const std::string& id, int64_t before) {
    if (id.empty() || before <= 0) {
        return;
    }
    std::lock_guard<std::mutex> lock(cutoff_mu);
    int64_t& slot = cutoff_ms[id];
    if (before > slot) {
        slot = before;
    }
}

int64_t cutoff_for(const std::string& id) {
    std::lock_guard<std::mutex> lock(cutoff_mu);
    const auto found = cutoff_ms.find(id);
    return found == cutoff_ms.end() ? 0 : found->second;
}

// The opening fetch treats a line at or before the forget cutoff as history.
// A line that arrives after that fetch is new even when its clock is behind.
bool opening_history(const session::client::Message& message) {
    const int64_t closed = opening_closed_ms.load();
    if (opening_done.load() && closed > 0 && steady_ms() - closed >= 10000) {
        return false;
    }
    const int64_t before = cutoff_for(message.conversation.to_string());
    const int64_t sent = session::epoch_ms(message.timestamp);
    return before > 0 && sent > 0 && sent <= before;
}

bool hold_opening(session::client::Message message, bool request) {
    if (opening_done.load()) {
        return false;
    }
    std::lock_guard<std::mutex> lock(opening_mu);
    if (opening_done.load()) {
        return false;
    }
    opening_last_ms.store(steady_ms());
    opening_lines.push_back(OpeningLine{std::move(message), request});
    return true;
}
std::mutex frame_mu;
bool serving = false;
volatile std::sig_atomic_t serve_stop = 0;

std::string expiration_name(session::config::expiration_mode mode) {
    if (mode == session::config::expiration_mode::after_send) {
        return "after-send";
    }
    if (mode == session::config::expiration_mode::after_read) {
        return "after-read";
    }
    return "off";
}

std::mutex request_seen_mu;
std::unordered_map<std::string, bool> request_seen;
std::mutex nick_mu;
std::unordered_map<std::string, std::string> seen_nicks;
std::mutex sync_cache_mu;
std::unordered_map<std::string, int> seen_pin_cfg;
std::unordered_map<std::string, bool> seen_blocked_cfg;
std::unordered_map<std::string, std::string> seen_held_cfg;
std::unordered_map<std::string, bool> seen_blocked_poll;
std::unordered_map<std::string, int> seen_unread_poll;
std::unordered_map<std::string, std::string> seen_windows_poll;
std::unordered_map<std::string, std::string> seen_convo_poll;
fs::path g_display_cache_dir;
std::mutex avatar_mu;
std::unordered_map<std::string, std::pair<std::string, std::string>> avatar_cached;
std::unordered_set<std::string> avatar_fetching;

void emit_frame(const nlohmann::json& payload);
void remember_blocked(const std::string& sender, bool blocked);
bool write_display_file(const fs::path& path, const std::vector<std::byte>& bytes);

bool valid_avatar_id(const std::string& id) {
    if (id.size() != 66) {
        return false;
    }
    return std::all_of(id.begin(), id.end(), [](unsigned char c) { return std::isxdigit(c) != 0; });
}

std::string avatar_ext_for(const std::vector<std::byte>& bytes) {
    auto b = [&](std::size_t i) -> unsigned char { return static_cast<unsigned char>(bytes[i]); };
    if (bytes.size() >= 8 && b(0) == 0x89 && b(1) == 'P' && b(2) == 'N' && b(3) == 'G' && b(4) == 0x0D && b(5) == 0x0A && b(6) == 0x1A && b(7) == 0x0A) {
        return ".png";
    }
    if (bytes.size() >= 3 && b(0) == 0xFF && b(1) == 0xD8 && b(2) == 0xFF) {
        return ".jpg";
    }
    if (bytes.size() >= 12 && b(0) == 'R' && b(1) == 'I' && b(2) == 'F' && b(3) == 'F' && b(8) == 'W' && b(9) == 'E' && b(10) == 'B' && b(11) == 'P') {
        return ".webp";
    }
    if (bytes.size() >= 6 && b(0) == 'G' && b(1) == 'I' && b(2) == 'F' && b(3) == '8' && (b(4) == '7' || b(4) == '9') && b(5) == 'a') {
        return ".gif";
    }
    return {};
}

void remove_avatar_files(const std::string& id, const std::string& keep_ext = {}) {
    if (!valid_avatar_id(id)) {
        return;
    }
    fs::path dir;
    {
        std::lock_guard<std::mutex> lock(avatar_mu);
        dir = g_display_cache_dir;
        if (keep_ext.empty()) {
            avatar_cached.erase(id);
        }
    }
    if (dir.empty()) {
        return;
    }
    std::error_code ec;
    for (const char* ext : {".png", ".jpg", ".webp", ".gif"}) {
        if (!keep_ext.empty() && keep_ext == ext) {
            continue;
        }
        fs::remove(dir / ("avatar-" + id + ext), ec);
    }
}

std::string lookup_cached_avatar(const std::string& id, const std::string& pic_url) {
    if (!valid_avatar_id(id)) {
        return {};
    }
    if (pic_url.empty()) {
        remove_avatar_files(id);
        return {};
    }
    std::string candidate;
    {
        std::lock_guard<std::mutex> lock(avatar_mu);
        const auto it = avatar_cached.find(id);
        if (it != avatar_cached.end() && it->second.first == pic_url) {
            candidate = it->second.second;
        }
    }
    if (!candidate.empty()) {
        std::error_code ec;
        if (fs::is_regular_file(candidate, ec)) {
            return candidate;
        }
        std::lock_guard<std::mutex> lock(avatar_mu);
        avatar_cached.erase(id);
    }
    return {};
}

void prefetch_contact_avatar(
        session::client::Client* live,
        const session::client::ConversationId& cid,
        const std::string& pic_url,
        std::function<void(const std::string&)> on_cached = {}) {
    const std::string id = cid.to_string();
    if (!live || !valid_avatar_id(id)) {
        return;
    }
    if (pic_url.empty()) {
        remove_avatar_files(id);
        return;
    }
    if (!lookup_cached_avatar(id, pic_url).empty()) {
        return;
    }
    fs::path dir;
    const std::string fetch_key = id + "|" + pic_url;
    {
        std::lock_guard<std::mutex> lock(avatar_mu);
        if (g_display_cache_dir.empty() || !avatar_fetching.insert(fetch_key).second) {
            return;
        }
        dir = g_display_cache_dir;
    }
    try {
        live->profile_picture(cid, [id, pic_url, fetch_key, dir, on_cached = std::move(on_cached)](auto got) {
            auto done = [&]() {
                std::lock_guard<std::mutex> lock(avatar_mu);
                avatar_fetching.erase(fetch_key);
            };
            std::string cached_path;
            try {
                if (got && *got && !(*got)->empty() && (*got)->size() <= 4 * 1024 * 1024) {
                    const std::string ext = avatar_ext_for(**got);
                    if (!ext.empty()) {
                        const fs::path path = dir / ("avatar-" + id + ext);
                        if (write_display_file(path, **got)) {
                            remove_avatar_files(id, ext);
                            cached_path = path.string();
                            std::lock_guard<std::mutex> lock(avatar_mu);
                            avatar_cached.insert_or_assign(id, std::make_pair(pic_url, cached_path));
                        }
                    }
                }
            } catch (...) {
            }
            done();
            if (!cached_path.empty() && on_cached) {
                try {
                    on_cached(cached_path);
                } catch (...) {
                }
            }
        });
    } catch (...) {
        std::lock_guard<std::mutex> lock(avatar_mu);
        avatar_fetching.erase(fetch_key);
    }
}

void clear_contact_caches(const std::string& id) {
    if (id.empty()) {
        return;
    }
    remember_blocked(id, false);
    remove_avatar_files(id);
    {
        std::lock_guard<std::mutex> lock(nick_mu);
        seen_nicks.erase(id);
    }
    {
        std::lock_guard<std::mutex> lock(request_seen_mu);
        request_seen.erase(id);
    }
    {
        std::lock_guard<std::mutex> lock(request_mu);
        request_ids.erase(id);
    }
    {
        std::lock_guard<std::mutex> lock(cutoff_mu);
        cutoff_ms.erase(id);
    }
    {
        std::lock_guard<std::mutex> lock(sync_cache_mu);
        seen_pin_cfg.erase(id);
        seen_blocked_cfg.erase(id);
        seen_held_cfg.erase(id);
        seen_blocked_poll.erase(id);
        seen_unread_poll.erase(id);
        seen_windows_poll.erase(id);
        seen_convo_poll.erase(id);
    }
}

// Emits a nickname once per distinct non-empty value. An empty observation
// is ignored and is not stored, so a later name still gets through.
void note_nick_id(const std::string& id, const std::string& name) {
    if (id.empty() || name.empty()) {
        return;
    }
    std::lock_guard<std::mutex> lock(nick_mu);
    const auto prior = seen_nicks.find(id);
    if (prior != seen_nicks.end() && prior->second == name) {
        return;
    }
    seen_nicks.insert_or_assign(id, name);
    emit_frame({{"e", "nickname"}, {"from", id}, {"name", name}});
}

void note_nick(const session::client::AnyConversation& chat) {
    const auto* dm = chat.dm();
    if (!dm) {
        return;
    }
    const std::string name = dm->nickname;
    if (name.empty()) {
        return;
    }
    note_nick_id(chat.id().to_string(), name);
}

void remember_blocked(const std::string& sender, bool blocked);
nlohmann::json block_window_frame(session::client::Client& client, const std::string& id);

// A fresh link's conversation object stays empty until sqlite is reread, while
// the contacts config already has the nickname, the pin, and the block.
// Read that directly. A fresh link reads a block from the contacts config.
void emit_synced_contacts(session::client::Client& client) {
    struct Row {
        std::string id;
        std::string nickname;
        int priority = 0;
        bool approved = false;
        bool blocked = false;
        int64_t before = 0;
    };
    std::vector<Row> rows;
    try {
        rows = client.core.call_get([&client] {
            std::vector<Row> out;
            auto& book = client.core.configs.contacts();
            for (auto it = book.begin(); it != book.end(); ++it) {
                const auto& entry = *it;
                if (entry.session_id.size() != 66) {
                    continue;
                }
                int64_t before = 0;
                if (auto stamp = client.core.globals.get_integer("s05.forget_before." + entry.session_id)) {
                    if (*stamp > 0) {
                        before = *stamp;
                    }
                }
                // Key d is seconds. The screen compares milliseconds.
                const int64_t standard = entry.delete_before.time_since_epoch().count();
                if (standard > 0 && standard * 1000 > before) {
                    before = standard * 1000;
                }
                out.push_back(Row{entry.session_id, entry.nickname, entry.priority, entry.approved, entry.blocked, before});
            }
            return out;
        });
    } catch (const std::exception&) {
        return;
    }
    for (const auto& row : rows) {
        // A fresh link reads the nickname from the contacts config. An empty
        // local nickname is not published over that name before the merge.
        note_nick_id(row.id, row.nickname);
        if (row.blocked) {
            bool emit_block = false;
            {
                std::lock_guard<std::mutex> lock(sync_cache_mu);
                const auto prior_block = seen_blocked_cfg.find(row.id);
                if (prior_block == seen_blocked_cfg.end() || !prior_block->second) {
                    seen_blocked_cfg.insert_or_assign(row.id, true);
                    emit_block = true;
                }
            }
            if (emit_block) {
                remember_blocked(row.id, true);
                nlohmann::json frame = {{"e", "blocked"}, {"from", row.id}, {"blocked", true}};
                auto windows = block_window_frame(client, row.id);
                if (!windows.is_null()) {
                    frame["windows"] = std::move(windows);
                }
                emit_frame(std::move(frame));
            }
        }
        if (!row.approved || row.priority < 0) {
            // A declined contact and a pending request are in the config while the
            // conversation object is still empty. Say so, instead of leaving them
            // to be filed as accepted chats.
            const std::string sig = std::to_string(row.priority) + (row.approved ? ":a" : ":r") + ":" + std::to_string(row.before);
            bool emit_held = false;
            {
                std::lock_guard<std::mutex> lock(sync_cache_mu);
                if (seen_held_cfg[row.id] != sig) {
                    seen_held_cfg.insert_or_assign(row.id, sig);
                    emit_held = true;
                }
            }
            if (emit_held) {
                nlohmann::json frame = {
                        {"e", "convo"},
                        {"from", row.id},
                        {"priority", row.priority},
                        {"request", !row.approved && row.priority >= 0},
                        {"ok", true},
                };
                // The cutoff still applies when the contact wrote again and is a
                // request. Priority is no longer negative, and the opening fetch
                // has to treat lines at or before the cutoff as history.
                if (row.before > 0) {
                    note_cutoff(row.id, row.before);
                    frame["before"] = row.before;
                }
                if (row.priority < 0) {
                    frame["hidden"] = true;
                }
                emit_frame(std::move(frame));
            }
            continue;
        }
        if (row.priority <= 0) {
            continue;
        }
        bool emit_pin = false;
        {
            std::lock_guard<std::mutex> lock(sync_cache_mu);
            const auto prior = seen_pin_cfg.find(row.id);
            if (prior == seen_pin_cfg.end() || prior->second != row.priority) {
                seen_pin_cfg.insert_or_assign(row.id, row.priority);
                emit_pin = true;
            }
        }
        if (!emit_pin) {
            continue;
        }
        emit_frame({
                {"e", "convo"},
                {"from", row.id},
                {"priority", row.priority},
                {"request", false},
                {"ok", true},
        });
    }
    contacts_read.store(true);
}

// True once, when a request we already observed becomes a normal chat.
// A first sight of request:false is not an approve. A hide is not one either.
bool note_request(const std::string& id, bool request, int priority) {
    std::lock_guard<std::mutex> lock(request_seen_mu);
    const auto prior = request_seen.find(id);
    const bool was = prior != request_seen.end() && prior->second;
    request_seen[id] = request;
    return was && !request && priority >= 0;
}

nlohmann::json convo_frame(const session::client::AnyConversation& chat, const std::string& id = "") {
    const bool request = chat.dm() && chat.dm()->request;
    const bool approved = note_request(chat.id().to_string(), request, chat.priority());
    nlohmann::json frame = {
            {"e", "convo"},
            {"id", id},
            {"from", chat.id().to_string()},
            {"priority", chat.priority()},
            {"muteUntil", chat.mute_until().time_since_epoch().count()},
            {"expMode", expiration_name(chat.exp_mode())},
            {"expSeconds", chat.exp_timer().count()},
            {"request", chat.dm() && chat.dm()->request},
            {"ok", true},
    };
    if (chat.dm()) {
        frame["awaiting"] = chat.dm()->awaiting_approval;
    }
    if (approved) {
        frame["approved"] = true;
    }
    return frame;
}

fs::path display_cache(const fs::path& db_path) {
    return db_path.parent_path() / "display-cache";
}

std::atomic<uint64_t> tmp_file_seq{1};

std::string truncate_utf8(const std::string& input, std::size_t max_bytes) {
    if (input.size() <= max_bytes) {
        return input;
    }
    std::size_t cut = max_bytes;
    while (cut > 0 && (static_cast<unsigned char>(input[cut]) & 0xC0) == 0x80) {
        --cut;
    }
    return input.substr(0, cut);
}

bool write_display_file(const fs::path& path, const std::vector<std::byte>& bytes) {
    std::error_code error;
    const fs::path parent = path.parent_path();
    fs::create_directories(parent, error);
    if (error) {
        return false;
    }
    ::chmod(parent.c_str(), 0700);
    const uint64_t seq = tmp_file_seq.fetch_add(1, std::memory_order_relaxed);
    const fs::path tmp = parent / (path.filename().string() + ".tmp." + std::to_string(::getpid()) + "." + std::to_string(seq));
    const int fd = ::open(tmp.c_str(), O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0600);
    if (fd < 0) {
        return false;
    }
    const auto* ptr = reinterpret_cast<const char*>(bytes.data());
    std::size_t left = bytes.size();
    while (left > 0) {
        const ssize_t wrote = ::write(fd, ptr, left);
        if (wrote < 0) {
            if (errno == EINTR) {
                continue;
            }
            ::close(fd);
            ::unlink(tmp.c_str());
            return false;
        }
        ptr += wrote;
        left -= static_cast<std::size_t>(wrote);
    }
    ::fchmod(fd, 0600);
    if (::close(fd) != 0) {
        ::unlink(tmp.c_str());
        return false;
    }
    if (::rename(tmp.c_str(), path.c_str()) != 0) {
        ::unlink(tmp.c_str());
        return false;
    }
    return true;
}

bool image_attachment(const session::client::Attachment& file) {
    if (file.voice_message) {
        return false;
    }
    if (file.content_type && session::image::is_displayable_image(*file.content_type)) {
        return true;
    }
    const std::string name = file.filename.value_or("");
    const auto dot = name.rfind('.');
    if (dot == std::string::npos) {
        return false;
    }
    std::string ext = name.substr(dot + 1);
    for (char& ch : ext) {
        ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
    }
    return ext == "png" || ext == "jpg" || ext == "jpeg" || ext == "webp" || ext == "gif";
}

// The library may run an attachment callback after the 90 second wait returns.
// The callback owns this state, and a late call finds ignored set and does nothing.
struct OwnedWait {
    std::mutex mu;
    std::condition_variable cv;
    bool finished = false;
    bool ignored = false;
    bool ok = false;
    std::string text;
    std::string error;
    std::vector<std::byte> bytes;
    std::optional<std::vector<std::byte>> picture;
};

bool wait_for_owned(
        const std::shared_ptr<OwnedWait>& wait,
        std::chrono::seconds timeout = 90s) {
    std::unique_lock<std::mutex> lock(wait->mu);
    if (!wait->cv.wait_for(lock, timeout, [wait] { return wait->finished; })) {
        wait->ignored = true;
        return false;
    }
    return true;
}

void emit_frame(const nlohmann::json& payload) {
    const std::string body = payload.dump();
    if (body.size() < 2 || body.size() > kMaxFrameBytes) {
        std::cerr << "dropped frame " << body.size() << " bytes\n";
        return;
    }
    const auto length = static_cast<uint32_t>(body.size());
    unsigned char head[4] = {
            static_cast<unsigned char>(length >> 24),
            static_cast<unsigned char>(length >> 16),
            static_cast<unsigned char>(length >> 8),
            static_cast<unsigned char>(length),
    };
    std::lock_guard<std::mutex> lock(frame_mu);
    std::cout.write(reinterpret_cast<const char*>(head), 4);
    std::cout.write(body.data(), body.size());
    std::cout.flush();
}

void on_serve_signal(int) {
    serve_stop = 1;
}

std::string hex_span(std::span<const std::byte> bytes) {
    static const char* digits = "0123456789abcdef";
    std::string out(bytes.size() * 2, '0');
    for (std::size_t i = 0; i < bytes.size(); ++i) {
        const auto value = static_cast<unsigned char>(bytes[i]);
        out[i * 2] = digits[value >> 4];
        out[i * 2 + 1] = digits[value & 0x0f];
    }
    return out;
}

std::string hex_bytes(const std::array<std::byte, 33>& bytes) {
    static const char* digits = "0123456789abcdef";
    std::string out(bytes.size() * 2, '0');
    for (std::size_t i = 0; i < bytes.size(); ++i) {
        const auto value = static_cast<unsigned char>(bytes[i]);
        out[i * 2] = digits[value >> 4];
        out[i * 2 + 1] = digits[value & 0x0f];
    }
    return out;
}

std::string single_line(std::string text) {
    for (char& c : text) {
        if (c == '\n' || c == '\r' || c == '\t') {
            c = ' ';
        }
    }
    return text;
}

std::string preserve_lines(const std::string& text) {
    std::string out;
    out.reserve(text.size());
    for (std::size_t i = 0; i < text.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(text[i]);
        if (c == '\r') {
            if (i + 1 < text.size() && text[i + 1] == '\n') {
                ++i;
            }
            out.push_back('\n');
        } else if (c == '\n') {
            out.push_back('\n');
        } else if (c == '\t') {
            out.push_back(' ');
        } else if (c >= 0x20 && c != 0x7f) {
            out.push_back(static_cast<char>(c));
        }
    }
    return out;
}

std::string profile_name(const auto& chat) {
    if (const auto* dm = chat.dm()) {
        return single_line(dm->name);
    }
    return {};
}

std::mutex blocked_mu;
std::unordered_set<std::string> blocked_senders;

bool sender_blocked(const std::string& sender) {
    std::lock_guard<std::mutex> lock(blocked_mu);
    return blocked_senders.count(sender) > 0;
}

void remember_blocked(const std::string& sender, bool blocked) {
    std::lock_guard<std::mutex> lock(blocked_mu);
    if (blocked) {
        blocked_senders.insert(sender);
    } else {
        blocked_senders.erase(sender);
    }
}

bool parse_positive_ms(std::string_view text, int64_t& out) {
    if (text.empty()) {
        return false;
    }
    const char* begin = text.data();
    const char* end = begin + text.size();
    auto parsed = std::from_chars(begin, end, out);
    return parsed.ec == std::errc{} && parsed.ptr == end && out > 0;
}

std::optional<std::vector<std::pair<int64_t, std::optional<int64_t>>>> load_local_block_windows(
        session::client::Client& client, const std::string& id) {
    auto raw = client.core.globals.get_text("s05.block_windows." + id);
    if (!raw) {
        return std::nullopt;
    }
    std::vector<std::pair<int64_t, std::optional<int64_t>>> out;
    std::string_view text{*raw};
    while (!text.empty()) {
        const auto comma = text.find(',');
        const auto piece = text.substr(0, comma == std::string_view::npos ? text.size() : comma);
        text.remove_prefix(std::min(text.size(), piece.size() + (comma == std::string_view::npos ? 0 : 1)));
        const auto dash = piece.find('-');
        if (dash == std::string_view::npos || dash == 0) {
            continue;
        }
        int64_t start = 0;
        if (!parse_positive_ms(piece.substr(0, dash), start)) {
            continue;
        }
        const auto end_text = piece.substr(dash + 1);
        if (end_text.empty()) {
            out.emplace_back(start, std::nullopt);
            continue;
        }
        int64_t end = 0;
        if (!parse_positive_ms(end_text, end) || end < start) {
            continue;
        }
        out.emplace_back(start, end);
    }
    return out;
}

void save_local_block_windows(
        session::client::Client& client,
        const std::string& id,
        const std::vector<std::pair<int64_t, std::optional<int64_t>>>& windows) {
    const std::string key = "s05.block_windows." + id;
    if (windows.empty()) {
        client.core.globals.erase(key);
        return;
    }
    std::string encoded;
    for (const auto& [start, end] : windows) {
        if (start <= 0) {
            continue;
        }
        if (end && *end < start) {
            continue;
        }
        if (!encoded.empty()) {
            encoded.push_back(',');
        }
        encoded += std::to_string(start);
        encoded.push_back('-');
        if (end) {
            encoded += std::to_string(*end);
        }
    }
    if (encoded.empty()) {
        client.core.globals.erase(key);
    } else {
        client.core.globals.set(key, encoded);
    }
}

nlohmann::json block_window_frame(session::client::Client& client, const std::string& id) {
    nlohmann::json windows = nlohmann::json::array();
    bool present = false;
    try {
        auto record = load_local_block_windows(client, id);
        if (record) {
            present = true;
            for (const auto& [start, end] : *record) {
                nlohmann::json row = nlohmann::json::array();
                row.push_back(start);
                row.push_back(end ? nlohmann::json(*end) : nlohmann::json(nullptr));
                windows.push_back(std::move(row));
            }
        }
    } catch (...) {
        present = false;
    }
    if (!present) {
        return nullptr;
    }
    return windows;
}

void drop_expired_windows(std::vector<std::pair<int64_t, std::optional<int64_t>>>& windows, int64_t at) {
    const int64_t horizon = at - 15LL * 24 * 60 * 60 * 1000;
    windows.erase(std::remove_if(windows.begin(), windows.end(), [&](const auto& span) {
        return span.second && *span.second < horizon;
    }), windows.end());
}

// Device-local hide cutoff stored in libsession's encrypted globals KV store.
// Never writes non-standard keys into the synced Contacts swarm config.
void write_forget_before(session::client::Client& client, const std::string& id, int64_t at) {
    if (at <= 0 || id.empty()) {
        return;
    }
    try {
        const std::string key = "s05.forget_before." + id;
        const auto current = client.core.globals.get_integer(key);
        if (!current || at > *current) {
            client.core.globals.set(key, at);
        }
    } catch (...) {
    }
}

void write_block_windows(session::client::Client& client, const std::string& id, bool blocked, int64_t at) {
    if (at <= 0) {
        at = session::epoch_ms(session::clock_now_ms());
    }
    try {
        auto record = load_local_block_windows(client, id);
        auto windows = record ? *record : std::vector<std::pair<int64_t, std::optional<int64_t>>>{};
        if (blocked) {
            if (windows.empty() || windows.back().second) {
                windows.emplace_back(at, std::nullopt);
            }
        } else if (!windows.empty() && !windows.back().second) {
            windows.back().second = at;
        }
        drop_expired_windows(windows, at);
        save_local_block_windows(client, id, windows);
    } catch (...) {
    }
}

// Desktop's MessageRequestResponse carries isApproved plus the sender's profile.
// The picture and its key travel together: a url without a key, or a key without
// a url, is omitted. A name alone is still sent.
// The profile is read on Core's loop. Taking a config schedules a flush there, and a
// flush serializes the configs, so a config is never read or written from this thread.
void fill_request_response(SessionProtos::Content& content, session::client::Client& client) {
    content.mutable_messagerequestresponse()->set_isapproved(true);
    auto* response = content.mutable_messagerequestresponse();
    client.core.call_get([&] {
        const auto& profile = client.core.configs.user_profile();
        const auto name = profile.get_name();
        const bool have_name = name && !name->empty();
        const auto pic = profile.get_profile_pic();
        const bool have_pic = static_cast<bool>(pic);
        if (!have_name && !have_pic) {
            return;
        }
        auto* shown = response->mutable_profile();
        if (have_name) {
            shown->set_displayname(std::string{*name});
        }
        if (have_pic) {
            shown->set_profilepicture(pic.url);
            response->set_profilekey(reinterpret_cast<const char*>(pic.key.data()), static_cast<int>(pic.key.size()));
        }
        const auto seconds = session::epoch_seconds(profile.get_profile_updated());
        if (seconds > 0) {
            shown->set_lastupdateseconds(static_cast<uint64_t>(seconds));
        }
    });
}

// Standard contacts `b` bit is the authority; local block windows are stored
// strictly in libsession's encrypted globals KV store (never in synced Contacts).
void align_block_windows(session::client::Client& client, const std::string& id, bool blocked, int64_t at) {
    if (at <= 0) {
        at = session::epoch_ms(session::clock_now_ms());
    }
    try {
        auto record = load_local_block_windows(client, id);
        if (!record && !blocked) {
            return;
        }
        auto windows = record ? *record : std::vector<std::pair<int64_t, std::optional<int64_t>>>{};
        bool changed = false;
        if (blocked) {
            if (windows.empty() || windows.back().second) {
                windows.emplace_back(at, std::nullopt);
                changed = true;
            }
        } else if (!windows.empty() && !windows.back().second) {
            windows.back().second = at;
            changed = true;
        }
        const auto size = windows.size();
        drop_expired_windows(windows, at);
        if (windows.size() != size) {
            changed = true;
        }
        if (changed) {
            save_local_block_windows(client, id, windows);
        }
    } catch (...) {
    }
}

using sc_native::send_state_name;
void resume_sync_copies(session::client::Client& client);

bool is_self_message(const session::client::Message& message) {
    return message.outgoing && message.conversation.to_string() == hex_bytes(message.sender);
}

struct LocalReactionRecord {
    std::string target_author;
    int64_t target_timestamp = 0;
    std::optional<int64_t> target_msgid;
    std::string reactor;
    std::string emoji;
    bool removed = false;
    int64_t updated_at = 0;
};

std::mutex reactions_mu;
std::unordered_map<std::string, std::vector<LocalReactionRecord>> reactions_cache;
session::client::Client* g_reactions_client = nullptr;

std::vector<LocalReactionRecord>& ensure_reactions_loaded_locked(const std::string& chat) {
    auto it = reactions_cache.find(chat);
    if (it != reactions_cache.end()) {
        return it->second;
    }
    auto& rows = reactions_cache[chat];
    if (g_reactions_client == nullptr) {
        return rows;
    }
    try {
        auto raw = g_reactions_client->core.globals.get_text("s05.reactions." + chat);
        if (!raw || raw->empty()) {
            return rows;
        }
        auto parsed = nlohmann::json::parse(*raw);
        if (!parsed.is_array()) {
            return rows;
        }
        for (const auto& item : parsed) {
            if (!item.is_object()) {
                continue;
            }
            LocalReactionRecord rec;
            rec.target_author = item.value("a", "");
            rec.target_timestamp = item.value("t", static_cast<int64_t>(0));
            if (item.contains("m") && item["m"].is_number_integer()) {
                rec.target_msgid = item["m"].get<int64_t>();
            }
            rec.reactor = item.value("r", "");
            rec.emoji = item.value("e", "");
            rec.removed = item.value("rm", false);
            rec.updated_at = item.value("u", static_cast<int64_t>(0));
            if (!rec.target_author.empty() && !rec.reactor.empty() && !rec.emoji.empty()) {
                rows.push_back(std::move(rec));
            }
        }
    } catch (...) {
    }
    return rows;
}

void save_reactions_locked(const std::string& chat, const std::vector<LocalReactionRecord>& rows) {
    if (g_reactions_client == nullptr) {
        return;
    }
    const std::string key = "s05.reactions." + chat;
    try {
        if (rows.empty()) {
            g_reactions_client->core.globals.erase(key);
            return;
        }
        nlohmann::json arr = nlohmann::json::array();
        for (const auto& r : rows) {
            nlohmann::json obj = {
                    {"a", r.target_author},
                    {"t", r.target_timestamp},
                    {"r", r.reactor},
                    {"e", r.emoji},
                    {"rm", r.removed},
                    {"u", r.updated_at},
            };
            if (r.target_msgid) {
                obj["m"] = *r.target_msgid;
            }
            arr.push_back(std::move(obj));
        }
        g_reactions_client->core.globals.set(key, arr.dump());
    } catch (...) {
    }
}

void clear_local_reactions(const std::string& chat) {
    std::lock_guard<std::mutex> lock(reactions_mu);
    reactions_cache.erase(chat);
    if (g_reactions_client != nullptr) {
        try {
            g_reactions_client->core.globals.erase("s05.reactions." + chat);
        } catch (...) {
        }
    }
}

bool apply_reaction_event(const session::client::ReactionEvent& ev, bool force_monotonic) {
    const std::string chat = ev.conversation.to_string();
    const std::string author = hex_bytes(ev.target_author);
    const std::string reactor = hex_bytes(ev.reactor);
    int64_t updated_at = session::epoch_ms(ev.timestamp);

    std::lock_guard<std::mutex> lock(reactions_mu);
    auto& rows = ensure_reactions_loaded_locked(chat);
    for (auto& existing : rows) {
        if (existing.target_author == author && existing.target_timestamp == ev.target_timestamp
            && existing.reactor == reactor && existing.emoji == ev.emoji) {
            if (force_monotonic && updated_at <= existing.updated_at) {
                updated_at = existing.updated_at + 1;
            }
            if (!force_monotonic && updated_at < existing.updated_at) {
                return false;
            }
            existing.removed = ev.removed;
            existing.updated_at = updated_at;
            if (ev.target_msgid) {
                existing.target_msgid = ev.target_msgid;
            }
            save_reactions_locked(chat, rows);
            return true;
        }
    }
    rows.push_back(LocalReactionRecord{
            .target_author = author,
            .target_timestamp = ev.target_timestamp,
            .target_msgid = ev.target_msgid,
            .reactor = reactor,
            .emoji = ev.emoji,
            .removed = ev.removed,
            .updated_at = updated_at,
    });
    save_reactions_locked(chat, rows);
    return true;
}

nlohmann::json reactions_json_for_target(
        const std::string& chat,
        const std::string& author,
        int64_t target_ts,
        std::optional<int64_t> target_msgid) {
    std::vector<const LocalReactionRecord*> active;
    std::lock_guard<std::mutex> lock(reactions_mu);
    const auto& rows = ensure_reactions_loaded_locked(chat);
    for (const auto& r : rows) {
        if (r.removed || r.target_author != author || r.target_timestamp != target_ts) {
            continue;
        }
        if (r.target_msgid && target_msgid && *r.target_msgid != *target_msgid) {
            continue;
        }
        active.push_back(&r);
    }
    std::sort(active.begin(), active.end(), [](const LocalReactionRecord* a, const LocalReactionRecord* b) {
        if (a->updated_at != b->updated_at) {
            return a->updated_at < b->updated_at;
        }
        return a->emoji < b->emoji;
    });
    nlohmann::json out = nlohmann::json::array();
    for (const auto* r : active) {
        out.push_back({
                {"emoji", r->emoji},
                {"from", r->reactor},
                {"sentAt", r->updated_at},
        });
    }
    return out;
}

nlohmann::json reactions_json(const session::client::Message& message) {
    return reactions_json_for_target(
            message.conversation.to_string(),
            hex_bytes(message.sender),
            session::epoch_ms(message.timestamp),
            std::nullopt);
}

void print_incoming(
        const session::client::Message& message,
        bool request,
        const std::string& name,
        bool history = false,
        const std::string& avatar = {}) {
    try {
        // Outgoing messages are this account's own sends, including ones another
        // linked device stored in our swarm. They belong in that conversation.
        const bool mine = message.outgoing;
        if (message.deleted) {
            const std::string hash = message.hash && !message.hash->empty()
                    ? *message.hash
                    : "id-" + std::to_string(message.id);
            std::lock_guard<std::mutex> lock(incoming_mu);
            if (!incoming_seen.insert("deleted:" + hash).second) {
                return;
            }
            if (serving) {
                emit_frame({
                        {"e", "deleted"},
                        {"hash", hash},
                        {"from", hex_bytes(message.sender)},
                        {"libraryId", message.id},
                        {"sentAt", session::epoch_ms(message.timestamp)},
                        {"scope", *message.deleted == session::client::Deletion::everywhere ? "everywhere" : "here"},
                });
            }
            return;
        }
        const std::string hash = message.hash && !message.hash->empty()
                ? *message.hash
                : "id-" + std::to_string(message.id);
        const std::string chat_id = message.conversation.to_string();
        const std::string sender = hex_bytes(message.sender);
        const int64_t sent_at = session::epoch_ms(message.timestamp);
        const std::string identity = message.id > 0 ? chat_id + "|" + std::to_string(message.id) : "";
        const std::string plain = preserve_lines(message.body);
        const bool unrenderable = (message.body.empty() && message.attachments.empty()) || plain.size() > 24 * 1024;
        const std::string body = unrenderable ? "This message type isn't supported yet" : plain;
        nlohmann::json files = nlohmann::json::array();
        for (const auto& file : message.attachments) {
            nlohmann::json item = {
                    {"index", file.index},
                    {"name", file.filename.value_or(file.voice_message ? "voice-note.m4a" : "file")},
                    {"size", file.size.value_or(0)},
                    {"voice", file.voice_message},
            };
            if (file.content_type) {
                item["type"] = *file.content_type;
            }
            files.push_back(std::move(item));
        }
        nlohmann::json reply = nullptr;
        if (message.reply) {
            reply = {
                    {"sentAt", session::epoch_ms(message.reply->timestamp)},
                    {"missing", !message.reply->message},
                    {"libraryId", message.reply->message_id ? *message.reply->message_id : 0},
            };
            if (message.reply->message) {
                reply["deleted"] = message.reply->message->deleted.has_value();
                reply["text"] = single_line(message.reply->message->body);
                reply["missing"] = false;
            }
        }
        const auto state_input = sc_native::send_state_input_from(message, is_self_message(message));
        const bool upload_retrying = message.id > 0 && upload_in_flight(message.id);
        {
            std::lock_guard<std::mutex> lock(incoming_mu);
            if (!sc_native::accept_incoming_frame(
                        incoming_seen, incoming_sent, hash, identity, state_input, upload_retrying)) {
                return;
            }
        }
        if (serving) {
            nlohmann::json frame = {
                    {"e", "incoming"},
                    {"hash", hash},
                    {"chat", chat_id},
                    {"from", sender},
                    {"text", body},
                    {"sentAt", sent_at},
                    {"libraryId", message.id},
                    {"files", files},
                    {"voice", std::any_of(message.attachments.begin(), message.attachments.end(), [](const auto& file) { return file.voice_message; })},
                    {"reply", reply},
                    {"reactions", reactions_json(message)},
                    {"request", request && !mine},
                    {"name", name},
                    {"mine", mine},
                    {"history", history},
                    {"blocked", history && sender_blocked(message.conversation.to_string())},
                    {"unsupported", unrenderable},
            };
            if (message.wire_expiry_mode == static_cast<int>(SessionProtos::Content::DELETE_AFTER_SEND)) {
                frame["expMode"] = "after-send";
            } else if (message.wire_expiry_mode == static_cast<int>(SessionProtos::Content::DELETE_AFTER_READ)) {
                frame["expMode"] = "after-read";
            }
            if (message.wire_expiry_seconds > 0) {
                frame["expSeconds"] = message.wire_expiry_seconds;
            }
            if (!avatar.empty() && !mine && !request && !history) {
                frame["avatar"] = avatar;
            }
            sc_native::annotate_incoming_send_state(frame, state_input);
            emit_frame(frame);
            return;
        }
        std::cout << "incoming " << hash << " " << sender << " " << body << "\n" << std::flush;
    } catch (...) {
        if (!serving) {
            return;
        }
        try {
            const std::string hash = message.hash && !message.hash->empty()
                    ? *message.hash
                    : "id-" + std::to_string(message.id);
            const bool mine = message.outgoing;
            const std::string chat_id = message.conversation.to_string();
            const std::string sender = hex_bytes(message.sender);
            emit_frame({
                    {"e", "incoming"},
                    {"hash", hash},
                    {"chat", chat_id},
                    {"from", sender},
                    {"text", "This message type isn't supported yet"},
                    {"sentAt", session::epoch_ms(message.timestamp)},
                    {"libraryId", message.id},
                    {"unsupported", true},
                    {"mine", mine},
                    {"history", history},
            });
        } catch (...) {
        }
    }
}

std::size_t incoming_count() {
    std::lock_guard<std::mutex> lock(incoming_mu);
    return incoming_seen.size();
}

void present_added(session::client::Client* live, const session::client::Message& message, bool request) {
    const bool history = opening_history(message);
    if (!live) {
        print_incoming(message, request, {}, history);
        return;
    }
    try {
        live->dm(message.conversation, [live, message, request, history](session::Expected<std::optional<session::client::DM>> result) {
            std::string name;
            std::string avatar;
            if (result) {
                const auto& found = *result;
                if (found) {
                    if (!found->display_name.empty()) {
                        name = found->display_name;
                    } else if (!found->name.empty()) {
                        name = found->name;
                    }
                    if (!request && !history && !message.outgoing && !found->blocked) {
                        const std::string cid = message.conversation.to_string();
                        const std::string& pic_url = found->picture.url;
                        avatar = lookup_cached_avatar(cid, pic_url);
                        if (avatar.empty() && !pic_url.empty()) {
                            prefetch_contact_avatar(live, message.conversation, pic_url);
                        }
                    }
                }
            }
            print_incoming(message, request, name, history, avatar);
        });
    } catch (const std::exception&) {
        print_incoming(message, request, {}, history);
    }
}

void release_opening(session::client::Client* live, bool force) {
    if (opening_done.load()) {
        return;
    }
    if (!force) {
        if (!swarm_ready.load()) {
            return;
        }
        const int64_t now = steady_ms();
        const int64_t last = opening_last_ms.load();
        const int64_t since_swarm = now - swarm_ready_ms.load();
        const bool quiet = last == 0 || now - last >= 2000;
        const bool cap = since_swarm >= 15000;
        if (!contacts_read.load() && !cap) {
            return;
        }
        if (!quiet && !cap) {
            return;
        }
    }
    std::vector<OpeningLine> lines;
    {
        std::lock_guard<std::mutex> lock(opening_mu);
        if (opening_done.load()) {
            return;
        }
        opening_done.store(true);
        opening_closed_ms.store(steady_ms());
        lines.swap(opening_lines);
    }
    for (const auto& line : lines) {
        present_added(live, line.message, line.request);
    }
}

void page_incoming(auto& chat) {
    bool request = false;
    if (chat.id().type() == session::client::ConversationId::Type::dm) {
        if (const auto* dm = chat.dm()) {
            remember_blocked(chat.id().to_string(), dm->blocked);
            request = dm->request;
        }
        if (request) {
            remember_request(chat.id().to_string());
        }
    }
    std::optional<session::client::MessageCursor> before;
    constexpr int kPage = 100;
    constexpr int kMaxPages = 50;
    for (int page = 0; page < kMaxPages; ++page) {
        std::vector<session::client::Message> batch;
        try {
            batch = chat.messages(kPage, before, session::await);
        } catch (...) {
            break;
        }
        const std::string name = profile_name(chat);
        for (const auto& message : batch) {
            print_incoming(message, request, name, true);
        }
        if (static_cast<int>(batch.size()) < kPage) {
            break;
        }
        before = batch.back().cursor();
    }
}

// UserProfile is this account's name. set_display_name stamps the current
// time when the text changes. A label passed at startup is not written:
// the config may still be empty because another device's name has not been
// read yet, and a write now would make that label win. S05_CLIENT_RENAME
// is an explicit rename and the only startup write.
void apply_saved_display_name(session::client::Client& client) {
    if (std::getenv("S05_CLIENT_RENAME") == nullptr) {
        return;
    }
    const char* saved = std::getenv("S05_CLIENT_DISPLAY_NAME");
    if (!saved || !*saved) {
        return;
    }
    const std::string current = client.display_name(session::await);
    if (current == saved) {
        return;
    }
    client.set_display_name(saved, session::await);
}

int serve_loop(session::client::Client& client, const fs::path& db_path) {
    std::signal(SIGTERM, on_serve_signal);
    std::signal(SIGINT, on_serve_signal);
    std::signal(SIGPIPE, SIG_IGN);
    client.core.set_retrieve_interval(5s);
    client.core.call_get([] {});
    apply_saved_display_name(client);
    // Publish our client metadata (s05 v0.9.10 + host description) for Protocol v2 Device Groups.
    try {
        auto [self_dev, _registered] = client.core.devices.device_info(session::await);
        auto updated = self_dev;
        updated.type = session::core::device::Type::Session_CLI;
        updated.version = {0, 9, 10};
        char host_buf[128] = {};
        if (::gethostname(host_buf, sizeof(host_buf) - 1) == 0 && host_buf[0] != '\0') {
            updated.description = truncate_utf8(single_line("s05 (" + std::string{host_buf} + ")"), 64);
        } else if (updated.description.empty()) {
            updated.description = "s05 (Linux)";
        }
        if (!updated.same_user_fields(self_dev)) {
            client.core.devices.update_info(updated, session::await);
        }
    } catch (...) {
    }
    auto own_profile_pic_url = [&]() -> std::string {
        try {
            return client.core.call_get([&client] {
                const auto pic = client.core.configs.user_profile().get_profile_pic();
                return pic ? pic.url : std::string{};
            });
        } catch (...) {
            return {};
        }
    };
    const std::string self_hex = client.core.globals.session_id_hex();
    auto prefetch_own_avatar = [&](const std::string& name, const std::string& pic_url) {
        if (pic_url.empty()) {
            remove_avatar_files(self_hex);
            return;
        }
        const std::string existing = lookup_cached_avatar(self_hex, pic_url);
        if (!existing.empty()) {
            emit_frame({{"e", "profile"}, {"name", name}, {"hasPhoto", true}, {"photoPath", existing}});
            return;
        }
        const auto me = session::client::ConversationId::dm(client.core.globals.session_id());
        prefetch_contact_avatar(&client, me, pic_url, [name](const std::string& path) {
            emit_frame({{"e", "profile"}, {"name", name}, {"hasPhoto", true}, {"photoPath", path}});
        });
    };
    std::string last_profile = client.display_name(session::await);
    std::string last_pic_url = own_profile_pic_url();
    auto emit_profile = [&] {
        const std::string name = client.display_name(session::await);
        const std::string pic_url = own_profile_pic_url();
        if (name == last_profile && pic_url == last_pic_url) {
            return;
        }
        last_profile = name;
        last_pic_url = pic_url;
        const bool has_photo = !pic_url.empty();
        if (!has_photo) {
            remove_avatar_files(self_hex);
        }
        nlohmann::json frame = {{"e", "profile"}, {"name", name}, {"hasPhoto", has_photo}};
        const std::string cached = has_photo ? lookup_cached_avatar(self_hex, pic_url) : std::string{};
        if (!cached.empty()) {
            frame["photoPath"] = cached;
        }
        emit_frame(frame);
        if (has_photo && cached.empty()) {
            prefetch_own_avatar(name, pic_url);
        }
    };
    emit_frame({{"e", "profile"}, {"name", last_profile}, {"hasPhoto", !last_pic_url.empty()}});
    const fs::path cache = network_cache(db_path);
    attach_mainnet(client, cache);
    ::chmod(cache.c_str(), 0700);
    ::chmod(db_path.c_str(), 0600);
    ::chmod((db_path.string() + "-wal").c_str(), 0600);
    ::chmod((db_path.string() + "-shm").c_str(), 0600);
    // Seed request/blocked state from existing conversations without bulk-dumping
    // thousands of historical messages on startup (queried on demand via
    // list_conversations and get_messages).
    auto prime_list = [&](auto chats) {
        for (auto& chat : chats) {
            if (chat.id().type() == session::client::ConversationId::Type::dm) {
                if (const auto* dm = chat.dm()) {
                    remember_blocked(chat.id().to_string(), dm->blocked);
                    if (dm->request) {
                        remember_request(chat.id().to_string());
                    }
                }
            }
        }
    };
    prime_list(client.conversations(session::await));
    prime_list(client.message_requests(session::await));
    std::error_code cache_error;
    const fs::path attachment_cache = db_path.parent_path() / "attachment-cache";
    fs::create_directories(attachment_cache, cache_error);
    if (!cache_error) {
        ::chmod(attachment_cache.c_str(), 0700);
        client.set_cache_dir(attachment_cache);
    }
    {
        std::lock_guard<std::mutex> lock(avatar_mu);
        g_display_cache_dir = display_cache(db_path);
    }
    if (!last_pic_url.empty()) {
        prefetch_own_avatar(last_profile, last_pic_url);
    }
    try {
        for (const auto& chat : client.conversations(session::await)) {
            if (chat.id().type() != session::client::ConversationId::Type::dm) {
                continue;
            }
            const auto* dm = chat.dm();
            if (!dm || dm->blocked || dm->request || chat.id().to_string() == self_hex) {
                continue;
            }
            prefetch_contact_avatar(&client, chat.id(), dm->picture.url);
        }
    } catch (...) {
    }
    std::string ready_display_name;
    try {
        ready_display_name = truncate_utf8(single_line(client.display_name(session::await)), 120);
    } catch (...) {
    }
    nlohmann::json ready_ui = nlohmann::json::object();
    for (const char* ui_key : {"theme", "notify_preview", "typing_indicators", "read_receipts", "downloaded_files"}) {
        try {
            if (auto val = client.core.globals.get_text(std::string{"s05.ui."} + ui_key)) {
                ready_ui[ui_key] = *val;
            }
        } catch (...) {
        }
    }
    emit_frame({
            {"e", "ready"},
            {"proto", kProtoVersion},
            {"sessionId", client.core.globals.session_id_hex()},
            {"displayName", ready_display_name},
            {"ui", std::move(ready_ui)},
    });
    std::optional<bool> last_emitted_reached;
    std::optional<bool> last_emitted_https;
    std::optional<bool> last_emitted_syncing;
    bool waiting_catchup = false;
    uint64_t catchup_baseline = 0;
    std::optional<std::chrono::steady_clock::time_point> catchup_started_at;
    std::optional<std::chrono::steady_clock::time_point> offline_since;
    auto last_sys_tick = std::chrono::system_clock::now();
    auto last_steady_tick = std::chrono::steady_clock::now();
    std::string last_route_sig = linux_default_route_signature();
    auto next_route_check = last_steady_tick + 5s;
    auto last_net_reset = last_steady_tick - 60s;
    auto next_names = std::chrono::steady_clock::now();
    std::unordered_map<std::string, std::string> emitted_names;
    std::atomic<bool> shutting_down{false};
    std::mutex async_workers_mu;
    std::vector<std::shared_ptr<OwnedWait>> tracked_waits;
    std::vector<std::thread> async_workers;
    auto spawn_async_wait = [&](const std::shared_ptr<OwnedWait>& wait, auto fn) {
        std::lock_guard<std::mutex> lock(async_workers_mu);
        tracked_waits.push_back(wait);
        async_workers.emplace_back([wait, &shutting_down, fn = std::move(fn)]() mutable {
            nlohmann::json result = fn(wait);
            if (!shutting_down.load(std::memory_order_acquire)) {
                emit_frame(result);
            }
        });
    };
    auto join_async_workers = [&]() {
        shutting_down.store(true, std::memory_order_release);
        std::vector<std::shared_ptr<OwnedWait>> waits;
        std::vector<std::thread> workers;
        {
            std::lock_guard<std::mutex> lock(async_workers_mu);
            waits.swap(tracked_waits);
            workers.swap(async_workers);
        }
        for (const auto& w : waits) {
            std::lock_guard<std::mutex> wl(w->mu);
            w->ignored = true;
            w->cv.notify_all();
        }
        for (auto& t : workers) {
            if (t.joinable()) {
                t.join();
            }
        }
    };

    std::unordered_map<std::string, nlohmann::json> finished;
    std::deque<std::string> finished_order;
    auto remember_finished = [&](const std::string& id, const nlohmann::json& result) {
        if (!finished.count(id)) {
            finished_order.push_back(id);
            while (finished_order.size() > kMaxFinishedEntries) {
                finished.erase(finished_order.front());
                finished_order.pop_front();
            }
        }
        finished[id] = result;
    };
    struct PendingSend {
        std::string id;
        std::string to;
        std::string body;
        std::string path;
        bool voice = false;
        int64_t reply_to = 0;
        int baseline = 0;
        int64_t library_id = 0;
        bool started = false;
        std::chrono::steady_clock::time_point deadline;
        std::optional<std::chrono::steady_clock::time_point> hash_wait_until;
        std::string state = "pending";
    };
    std::unordered_map<std::string, std::deque<PendingSend>> send_queues;
    // An upload to the file server. Three retries, then the real error is reported.
    // This retries the upload only. A send whose result is unknown is not sent again.
    struct UploadTry {
        int failures = 0;
        std::string error;
        bool waiting = false;
        bool terminal = false;
        std::chrono::steady_clock::time_point next{};
    };
    std::mutex upload_mu;
    std::unordered_map<std::string, UploadTry> upload_tries;
    constexpr int upload_retry_ms[] = {2000, 5000, 10000};
    auto note_upload = [&](const std::string& id, const session::Error& err) {
        std::string line;
        {
            std::lock_guard<std::mutex> lock(upload_mu);
            auto& slot = upload_tries[id];
            slot.error = err.message;
            const bool again = err.code == session::client::err::upload_failed && slot.failures < 3;
            if (again) {
                const int delay = upload_retry_ms[slot.failures];
                slot.failures += 1;
                slot.waiting = true;
                slot.terminal = false;
                slot.next = std::chrono::steady_clock::now() + std::chrono::milliseconds(delay);
                line = "upload " + id + " failed: " + err.message + "; retry " + std::to_string(slot.failures)
                        + " in " + std::to_string(delay / 1000) + "s";
            } else {
                slot.failures += 1;
                slot.waiting = false;
                slot.terminal = true;
                line = "upload " + id + " failed: " + err.message + "; not retried again";
            }
        }
        emit_frame({{"e", "debug"}, {"line", line}});
    };
    auto upload_progress = [&](const std::string& progress_id) {
        return [progress_id, note_upload](
                       size_t,
                       int64_t sent,
                       int64_t total,
                       std::optional<session::Expected<void>> result) {
            if (result && !result->has_value()) {
                note_upload(progress_id, result->error());
                return;
            }
            emit_frame({
                    {"e", "progress"},
                    {"id", progress_id},
                    {"sent", sent},
                    {"total", total},
            });
        };
    };
    enum class UploadStep { none, wait, retry, give_up };
    auto upload_step = [&](const std::string& id, std::string& error) {
        std::lock_guard<std::mutex> lock(upload_mu);
        const auto found = upload_tries.find(id);
        if (found == upload_tries.end()) {
            return UploadStep::none;
        }
        auto& slot = found->second;
        error = slot.error;
        if (slot.terminal) {
            return UploadStep::give_up;
        }
        if (!slot.waiting) {
            return UploadStep::none;
        }
        if (std::chrono::steady_clock::now() < slot.next) {
            return UploadStep::wait;
        }
        slot.waiting = false;
        return UploadStep::retry;
    };
    auto finish_send = [&](PendingSend& job, const std::string& state, const std::string& error = std::string{}) {
        emit_frame({
                {"e", "debug"},
                {"line", "send " + job.id + " " + state + " library " + std::to_string(job.library_id)
                        + " was " + job.state + (state == "sent" ? "; recipient swarm stored it" : "; not sent again")},
        });
        nlohmann::json result = sc_native::format_finish_send(job.id, job.library_id, state, error);
        if (job.library_id > 0) {
            try {
                if (auto msg = client.message(job.library_id, session::await)) {
                    const int64_t ts = session::epoch_ms(msg->timestamp);
                    if (ts > 0) {
                        result["sentAt"] = ts;
                    }
                    if (msg->hash && !msg->hash->empty()) {
                        result["hash"] = *msg->hash;
                    }
                }
            } catch (...) {
            }
        }
        remember_finished(job.id, result);
        {
            std::lock_guard<std::mutex> lock(upload_mu);
            upload_tries.erase(job.id);
        }
        if (job.library_id > 0) {
            std::lock_guard<std::mutex> lock(upload_guard_mu);
            active_upload_ids.erase(job.library_id);
        }
        emit_frame(result);
    };
    auto pump_sends = [&]() {
        for (auto it = send_queues.begin(); it != send_queues.end();) {
            auto& queue = it->second;
            if (queue.empty()) {
                it = send_queues.erase(it);
                continue;
            }
            auto& job = queue.front();
            bool done = false;
            if (!job.started) {
                bool reached = false;
                try {
                    reached = client.core.call_get([&client] {
                        if (client.core.swarm_node().has_value()) {
                            return true;
                        }
                        auto* net = client.core.network();
                        return net != nullptr &&
                                net->get_status() == session::network::ConnectionStatus::connected;
                    });
                } catch (...) {
                    reached = false;
                }
                if (!reached) {
                    ++it;
                    continue;
                }
                try {
                    auto conversation = session::client::ConversationId::parse(job.to);
                    auto count_sent = [&]() {
                        int sent = 0;
                        auto convo = client.dm(conversation, session::await);
                        if (!convo) {
                            return 0;
                        }
                        for (const auto& message : convo->messages(20, session::await)) {
                            if (message.outgoing && message.body == job.body && message.send_state &&
                                    send_state_name(*message.send_state) == "sent") {
                                sent += 1;
                            }
                        }
                        return sent;
                    };
                    job.baseline = count_sent();
                    session::client::OutgoingMessage outgoing{.body = job.body};
                    if (job.reply_to > 0) {
                        outgoing.reply_to = job.reply_to;
                    }
                    if (!job.path.empty()) {
                        session::client::OutgoingAttachment file;
                        file.path = job.path;
                        file.voice_message = job.voice;
                        outgoing.attachments.push_back(std::move(file));
                    }
                    // One job, one library send. The timestamp and msgid belong to that
                    // call. A later command with the same id does not start another.
                    if (job.path.empty()) {
                        job.library_id = client.send_message(conversation, std::move(outgoing), session::await);
                    } else {
                        job.library_id = client.send_message(
                                conversation,
                                std::move(outgoing),
                                upload_progress(job.id),
                                session::await);
                        if (job.library_id > 0) {
                            std::lock_guard<std::mutex> lock(upload_guard_mu);
                            active_upload_ids.insert(job.library_id);
                        }
                    }
                    job.started = true;
                    job.deadline = std::chrono::steady_clock::now() + 90s;
                    emit_frame({
                            {"e", "send"},
                            {"id", job.id},
                            {"phase", "stored"},
                            {"libraryId", job.library_id},
                            {"accepted", false},
                            {"unknown", false},
                            {"state", "pending"},
                    });
                } catch (...) {
                    finish_send(job, "failed");
                    done = true;
                }
            } else {
                bool sync_open = false;
                bool recipient_confirmed = false;
                bool has_hash = false;
                // The library's failed is not proof that no swarm node stored the message.
                // A partial store still reaches the recipient. Failed stays reserved for an
                // upload that never reached the swarm. Anything else we cannot prove is unknown.
                std::string outcome = "unknown";
                try {
                    auto msg = client.message(job.library_id, session::await);
                    std::optional<sc_native::SendStateInput> input;
                    if (msg) {
                        has_hash = msg->hash && !msg->hash->empty();
                        input = sc_native::send_state_input_from(*msg, is_self_message(*msg));
                    }
                    const auto decision = sc_native::inspect_pump_send(job.state, input);
                    job.state = decision.next_state;
                    outcome = decision.outcome;
                    sync_open = decision.sync_open;
                    recipient_confirmed = decision.recipient_confirmed;
                    if (decision.kick_sync) {
                        try {
                            client.sync_delivered(job.library_id, session::await);
                        } catch (...) {
                        }
                    }
                } catch (...) {
                    // Keep the last known state. Pending and sending stay in this queue.
                }
                // recipient_stored == true proves the recipient swarm accepted the send.
                // Sync copy retries run in the background without stalling. This does not send again.
                if (job.state == "failed") {
                    std::string upload_error;
                    const auto step = upload_step(job.id, upload_error);
                    if (step == UploadStep::wait) {
                        ++it;
                        continue;
                    }
                    if (step == UploadStep::retry) {
                        bool started = false;
                        try {
                            started = client.retry_send(job.library_id, upload_progress(job.id), session::await);
                        } catch (...) {
                            started = false;
                        }
                        if (started) {
                            job.state = "uploading";
                            ++it;
                            continue;
                        }
                        finish_send(job, "failed", upload_error);
                        done = true;
                    } else if (step == UploadStep::give_up) {
                        finish_send(job, "failed", upload_error);
                        done = true;
                    } else {
                        finish_send(job, outcome);
                        done = true;
                    }
                } else if (job.state == "unsendable" || (job.state == "sent" && (!sync_open || recipient_confirmed))) {
                    if (job.state == "sent" && recipient_confirmed && sync_open && !has_hash) {
                        const auto now_tp = std::chrono::steady_clock::now();
                        if (!job.hash_wait_until) {
                            job.hash_wait_until = now_tp + 1500ms;
                        }
                        if (now_tp < *job.hash_wait_until) {
                            ++it;
                            continue;
                        }
                    }
                    finish_send(job, job.state);
                    done = true;
                } else if (std::chrono::steady_clock::now() >= job.deadline) {
                    finish_send(job, "unknown");
                    done = true;
                }
            }
            if (done) {
                queue.pop_front();
                continue;
            }
            ++it;
        }
    };
    std::string pending;
    try {
        client.retry_request_responses();
    } catch (...) {
    }
    while (!serve_stop) {
        nlohmann::json command;
        try {
        pump_sends();
        {
            const auto now_sys = std::chrono::system_clock::now();
            const auto now_steady = std::chrono::steady_clock::now();
            const auto sys_delta =
                    std::chrono::duration_cast<std::chrono::seconds>(now_sys - last_sys_tick);
            const auto steady_delta =
                    std::chrono::duration_cast<std::chrono::seconds>(now_steady - last_steady_tick);
            const auto sleep_drift = sys_delta - steady_delta;
            last_sys_tick = now_sys;
            last_steady_tick = now_steady;

            bool need_net_reset = (sleep_drift >= 15s || sleep_drift <= -15s);
            const char* reset_reason = need_net_reset ? "system wake" : nullptr;
            if (now_steady >= next_route_check) {
                next_route_check = now_steady + 5s;
                const std::string route_now = linux_default_route_signature();
                if (route_now != last_route_sig) {
                    const bool came_up_or_switched = !route_now.empty();
                    last_route_sig = route_now;
                    if (came_up_or_switched && !need_net_reset) {
                        need_net_reset = true;
                        reset_reason = "route change";
                    }
                }
            }

            if (need_net_reset && now_steady - last_net_reset >= 5s) {
                last_net_reset = now_steady;
                try {
                    if (auto* net = client.core.call_get([&client] { return client.core.network(); })) {
                        net->suspend();
                        net->resume(true);
                    }
                } catch (...) {
                }
                emit_frame({{"e", "debug"}, {"line", std::string{"network reset after "} + (reset_reason ? reset_reason : "change")}});
                waiting_catchup = false;
                catchup_started_at.reset();
                if (last_emitted_reached == true) {
                    last_emitted_reached = false;
                    last_emitted_https = false;
                    last_emitted_syncing = false;
                    offline_since.reset();
                    emit_frame({{"e", "swarm"}, {"reached", false}, {"transport", "quic"}, {"syncing", false}});
                }
            }

            bool net_connected = false;
            bool https_fallback = false;
            bool retrieving = false;
            uint64_t completed_retrieves = 0;
            try {
                client.core.call_get([&] {
                    if (auto* net = client.core.network()) {
                        net_connected =
                                net->get_status() == session::network::ConnectionStatus::connected;
                    }
                    retrieving = client.core.is_retrieving();
                    completed_retrieves = client.core.completed_retrieves();
                });
            } catch (...) {
            }

            const bool online_now = net_connected;
            if (online_now) {
                offline_since.reset();
                const bool newly_online = (last_emitted_reached != true);
                if (newly_online) {
                    if (!swarm_ready.exchange(true)) {
                        swarm_ready_ms.store(steady_ms());
                    }
                    if (completed_retrieves == 0 || last_emitted_reached == false) {
                        waiting_catchup = true;
                        catchup_baseline = completed_retrieves;
                        catchup_started_at = now_steady;
                        try {
                            client.core.retrieve_now();
                        } catch (...) {
                        }
                    }
                }
                if (waiting_catchup) {
                    const bool done_retrieve = completed_retrieves > catchup_baseline;
                    const bool gave_up = !retrieving && catchup_started_at &&
                            (now_steady - *catchup_started_at >= 2s);
                    if (done_retrieve || gave_up) {
                        waiting_catchup = false;
                        catchup_started_at.reset();
                    }
                }
                const bool syncing_now = waiting_catchup;
                if (last_emitted_reached != true || last_emitted_https != https_fallback ||
                        last_emitted_syncing != syncing_now) {
                    last_emitted_reached = true;
                    last_emitted_https = https_fallback;
                    last_emitted_syncing = syncing_now;
                    emit_frame({
                            {"e", "swarm"},
                            {"reached", true},
                            {"transport", https_fallback ? "https" : "quic"},
                            {"syncing", syncing_now},
                    });
                    if (newly_online) {
                        emit_profile();
                        resume_sync_copies(client);
                    }
                }
            } else {
                waiting_catchup = false;
                catchup_started_at.reset();
                if (last_emitted_reached == true) {
                    if (!offline_since) {
                        offline_since = now_steady;
                    } else if (now_steady - *offline_since >= 4s) {
                        last_emitted_reached = false;
                        last_emitted_https = false;
                        last_emitted_syncing = false;
                        offline_since.reset();
                        emit_frame({
                                {"e", "swarm"},
                                {"reached", false},
                                {"transport", https_fallback ? "https" : "quic"},
                                {"syncing", false},
                        });
                    }
                }
            }
        }
        release_opening(&client, false);
        struct pollfd fd {};
        fd.fd = STDIN_FILENO;
        fd.events = POLLIN;
        const int waited = poll(&fd, 1, 200);
        if (serve_stop) {
            break;
        }
        if (waited < 0) {
            if (errno == EINTR) {
                continue;
            }
            break;
        }
        if (waited == 0 || (fd.revents & POLLIN) == 0) {
            if (waited == 0) {
                emit_profile();
                const auto now = std::chrono::steady_clock::now();
                if (names_dirty.exchange(false) || now >= next_names) {
                    next_names = now + 5s;
                    try {
                        auto publish = [&](auto chats) {
                            for (auto& chat : chats) {
                                if (chat.id().type() != session::client::ConversationId::Type::dm) {
                                    continue;
                                }
                                const std::string id = chat.id().to_string();
                                const std::string name = profile_name(chat);
                                if (name.empty() || emitted_names[id] == name) {
                                    continue;
                                }
                                emitted_names[id] = name;
                                emit_frame({{"e", "name"}, {"from", id}, {"name", name}});
                            }
                        };
                        publish(client.conversations(session::await));
                        publish(client.message_requests(session::await));
                        static std::unordered_map<std::string, int64_t> listed;
                        std::unordered_map<std::string, int64_t> listed_now;
                        auto note_block = [&](auto chats) {
                            for (auto& chat : chats) {
                                if (chat.id().type() != session::client::ConversationId::Type::dm) {
                                    continue;
                                }
                                const auto* dm = chat.dm();
                                if (!dm) {
                                    continue;
                                }
                                const std::string id = chat.id().to_string();
                                listed_now[id] = chat.last_activity().time_since_epoch().count();
                                remember_blocked(id, dm->blocked);
                                align_block_windows(client, id, dm->blocked, session::epoch_ms(session::clock_now_ms()));
                                const nlohmann::json windows = block_window_frame(client, id);
                                const std::string window_sig = windows.is_null() ? std::string{} : windows.dump();
                                bool emit_blocked_now = false;
                                {
                                    std::lock_guard<std::mutex> lock(sync_cache_mu);
                                    const bool windows_changed = seen_windows_poll[id] != window_sig;
                                    if (windows_changed) {
                                        seen_windows_poll[id] = window_sig;
                                    }
                                    const auto prior = seen_blocked_poll.find(id);
                                    if (prior == seen_blocked_poll.end()) {
                                        seen_blocked_poll[id] = dm->blocked;
                                        emit_blocked_now = dm->blocked || !windows.is_null();
                                    } else if (prior->second != dm->blocked || windows_changed) {
                                        prior->second = dm->blocked;
                                        emit_blocked_now = true;
                                    }
                                }
                                if (emit_blocked_now) {
                                    nlohmann::json frame = {{"e", "blocked"}, {"from", id}, {"blocked", dm->blocked}};
                                    if (!windows.is_null()) {
                                        frame["windows"] = windows;
                                    }
                                    emit_frame(std::move(frame));
                                }
                                note_nick(chat);
                                bool emit_unread_now = false;
                                {
                                    std::lock_guard<std::mutex> lock(sync_cache_mu);
                                    if (!seen_unread_poll.count(id) || seen_unread_poll[id] != chat.unread()) {
                                        seen_unread_poll[id] = chat.unread();
                                        emit_unread_now = true;
                                    }
                                }
                                if (emit_unread_now) {
                                    emit_frame({{"e", "read"}, {"from", id}, {"unread", chat.unread()}});
                                }
                                const std::string signature = std::to_string(chat.priority()) + ":" +
                                        std::to_string(chat.mute_until().time_since_epoch().count()) + ":" +
                                        expiration_name(chat.exp_mode()) + ":" +
                                        std::to_string(chat.exp_timer().count()) + ":" +
                                        (dm->request ? "r" : "c");
                                bool emit_convo_now = false;
                                {
                                    std::lock_guard<std::mutex> lock(sync_cache_mu);
                                    if (seen_convo_poll[id] != signature) {
                                        seen_convo_poll[id] = signature;
                                        emit_convo_now = true;
                                    }
                                }
                                if (emit_convo_now) {
                                    emit_frame(convo_frame(chat));
                                }
                            }
                        };
                        note_block(client.conversations(session::await));
                        note_block(client.message_requests(session::await));
                        emit_synced_contacts(client);
                        // A contact hidden or deleted on another device leaves both lists. One miss
                        // can be a request turning into a conversation, so report only on the second
                        // pass: absent from contacts config means deleted ("removed"); still present
                        // means hidden (priority -1).
                        static std::unordered_set<std::string> gone_once;
                        std::unordered_set<std::string> still_gone;
                        for (const auto& [id, before] : listed) {
                            if (listed_now.count(id)) continue;
                            if (!gone_once.count(id)) {
                                still_gone.insert(id);
                                listed_now[id] = before;
                                continue;
                            }
                            bool in_contacts = false;
                            try {
                                in_contacts = client.core.call_get([&] {
                                    return client.core.configs.contacts().get(id).has_value();
                                });
                            } catch (...) {
                                in_contacts = false;
                            }
                            if (!in_contacts) {
                                clear_contact_caches(id);
                                emit_frame({{"e", "removed"}, {"from", id}});
                            } else {
                                emit_frame({{"e", "convo"}, {"from", id}, {"priority", -1}, {"request", known_request(id)}, {"hidden", true}, {"before", before}, {"ok", true}});
                            }
                        }
                        gone_once.swap(still_gone);
                        listed = std::move(listed_now);
                    } catch (const std::exception&) {
                        names_dirty = true;
                    }
                }
                if (requests_dirty.exchange(false)) {
                    try {
                        for (auto& chat : client.message_requests(session::await)) {
                            if (chat.id().type() != session::client::ConversationId::Type::dm) {
                                continue;
                            }
                            const std::string id = chat.id().to_string();
                            bool fresh = false;
                            {
                                std::lock_guard<std::mutex> lock(request_mu);
                                fresh = request_ids.insert(id).second;
                            }
                            if (fresh) {
                                emit_frame({{"e", "request"}, {"from", id}});
                            }
                        }
                    } catch (const std::exception&) {
                        requests_dirty = true;
                    }
                }
            }
            if (fd.revents & (POLLERR | POLLHUP | POLLNVAL)) {
                break;
            }
            continue;
        }
        char buf[4096];
        const ssize_t got = ::read(STDIN_FILENO, buf, sizeof buf);
        if (got == 0) {
            break;
        }
        if (got < 0) {
            if (errno == EINTR) {
                continue;
            }
            break;
        }
        pending.append(buf, static_cast<std::size_t>(got));
        if (pending.size() > 1024 * 1024) {
            emit_frame({{"e", "fatal"}, {"error", "command buffer exceeded"}});
            break;
        }
        while (pending.size() >= 4 && !serve_stop) {
            const auto length = (static_cast<uint32_t>(static_cast<unsigned char>(pending[0])) << 24) |
                    (static_cast<uint32_t>(static_cast<unsigned char>(pending[1])) << 16) |
                    (static_cast<uint32_t>(static_cast<unsigned char>(pending[2])) << 8) |
                    static_cast<uint32_t>(static_cast<unsigned char>(pending[3]));
            if (length < 2 || length > kMaxFrameBytes) {
                emit_frame({{"e", "fatal"}, {"error", "malformed command"}});
                serve_stop = 1;
                break;
            }
            if (pending.size() < 4 + length) {
                break;
            }
            const std::string body = pending.substr(4, length);
            pending.erase(0, 4 + length);
            try {
                command = nlohmann::json::parse(body);
            } catch (...) {
                emit_frame({{"e", "fatal"}, {"error", "malformed command"}});
                serve_stop = 1;
                break;
            }
            if (command.value("c", "") == "list_conversations") {
                const std::string id = command.value("id", "");
                nlohmann::json list = nlohmann::json::array();
                nlohmann::json result = {{"e", "conversations"}, {"id", id}, {"ok", false}};
                std::size_t budget_used = 256;
                constexpr std::size_t kBudgetLimit = kMaxFrameBytes - 512;
                try {
                    const std::string self_id = client.core.globals.session_id_hex();
                    auto append_chats = [&](auto chats, bool force_request) {
                        for (auto& chat : chats) {
                            if (chat.id().type() != session::client::ConversationId::Type::dm) {
                                continue;
                            }
                            const auto* dm = chat.dm();
                            const std::string cid = chat.id().to_string();
                            const bool is_req = force_request || (dm && dm->request);
                            if (dm && !is_req && !dm->blocked && cid != self_id) {
                                prefetch_contact_avatar(&client, chat.id(), dm->picture.url);
                            }
                            std::string preview;
                            try {
                                auto recent = chat.messages(1, std::nullopt, session::await);
                                if (!recent.empty()) {
                                    preview = truncate_utf8(single_line(recent.front().body), 200);
                                }
                            } catch (...) {
                            }
                            nlohmann::json item = {
                                    {"id", cid},
                                    {"self", cid == self_id},
                                    {"name", truncate_utf8(dm ? single_line(dm->name) : "", 120)},
                                    {"nickname", truncate_utf8(dm ? single_line(dm->nickname) : "", 120)},
                                    {"priority", chat.priority()},
                                    {"unread", chat.unread()},
                                    {"request", force_request || (dm && dm->request)},
                                    {"awaiting", dm ? dm->awaiting_approval : false},
                                    {"blocked", dm ? dm->blocked : false},
                                    {"muteUntil", chat.mute_until().time_since_epoch().count()},
                                    {"expMode", expiration_name(chat.exp_mode())},
                                    {"expSeconds", chat.exp_timer().count()},
                                    {"lastActivity", chat.last_activity().time_since_epoch().count()},
                                    {"preview", preview},
                            };
                            const std::size_t item_bytes = item.dump().size() + 2;
                            if (budget_used + item_bytes > kBudgetLimit) {
                                break;
                            }
                            budget_used += item_bytes;
                            list.push_back(std::move(item));
                        }
                    };
                    append_chats(client.conversations(session::await), false);
                    append_chats(client.message_requests(session::await), true);
                    result["ok"] = true;
                    result["conversations"] = std::move(list);
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "get_messages") {
                const std::string id = command.value("id", "");
                const std::string who = command.value("who", "");
                int limit = command.value("limit", 50);
                if (limit < 1) {
                    limit = 1;
                }
                if (limit > 200) {
                    limit = 200;
                }
                const int64_t before_id = command.value("beforeId", static_cast<int64_t>(0));
                nlohmann::json result = {
                        {"e", "messages"},
                        {"id", id},
                        {"who", who},
                        {"ok", false},
                        {"hasMore", false},
                        {"messages", nlohmann::json::array()},
                };
                try {
                    auto parsed = session::client::ConversationId::parse(who);
                    if (auto chat = client.conversation(parsed, session::await)) {
                        std::optional<session::client::MessageCursor> cursor;
                        if (before_id > 0) {
                            if (auto anchor = client.message(before_id, session::await)) {
                                cursor = anchor->cursor();
                            }
                        }
                        auto batch = chat->messages(limit + 1, cursor, session::await);
                        bool has_more = static_cast<int>(batch.size()) > limit;
                        if (has_more) {
                            batch.erase(batch.begin() + limit, batch.end());
                        }
                        // Pack newest-first within the 64 KiB frame budget, then reverse to chronological.
                        std::vector<nlohmann::json> packed;
                        std::size_t budget_used = 256;
                        constexpr std::size_t kBudgetLimit = kMaxFrameBytes - 512;
                        const std::string peer_name = truncate_utf8(profile_name(*chat), 120);
                        for (const auto& message : batch) {
                            const bool mine = message.outgoing;
                            const std::string hash = message.hash && !message.hash->empty()
                                    ? *message.hash
                                    : "id-" + std::to_string(message.id);
                            const std::string plain = preserve_lines(message.body);
                            const bool unrenderable =
                                    (message.body.empty() && message.attachments.empty()) || plain.size() > 24 * 1024;
                            const std::string body =
                                    unrenderable ? "This message type isn't supported yet" : plain;
                            nlohmann::json files = nlohmann::json::array();
                            bool has_voice = false;
                            for (const auto& file : message.attachments) {
                                if (files.size() >= 16) {
                                    break;
                                }
                                const std::string raw_name = file.filename.value_or(file.voice_message ? "voice-note.m4a" : "file");
                                nlohmann::json item = {
                                        {"index", file.index},
                                        {"name", truncate_utf8(raw_name, 255)},
                                        {"size", file.size.value_or(0)},
                                        {"voice", file.voice_message},
                                };
                                if (file.content_type) {
                                    item["type"] = truncate_utf8(*file.content_type, 128);
                                }
                                if (file.voice_message) {
                                    has_voice = true;
                                }
                                files.push_back(std::move(item));
                            }
                            nlohmann::json reply = nullptr;
                            if (message.reply) {
                                reply = {
                                        {"sentAt", session::epoch_ms(message.reply->timestamp)},
                                        {"missing", !message.reply->message},
                                        {"libraryId", message.reply->message_id ? *message.reply->message_id : 0},
                                };
                                if (message.reply->message) {
                                    const bool reply_deleted = message.reply->message->deleted.has_value();
                                    reply["deleted"] = reply_deleted;
                                    if (!reply_deleted) {
                                        reply["text"] = truncate_utf8(single_line(message.reply->message->body), 200);
                                    }
                                    reply["missing"] = false;
                                }
                            }
                            nlohmann::json row = {
                                    {"hash", hash},
                                    {"libraryId", message.id},
                                    {"chat", message.conversation.to_string()},
                                    {"from", hex_bytes(message.sender)},
                                    {"name", peer_name},
                                    {"text", body},
                                    {"sentAt", session::epoch_ms(message.timestamp)},
                                    {"mine", mine},
                                    {"history", true},
                                    {"files", std::move(files)},
                                    {"voice", has_voice},
                                    {"reply", std::move(reply)},
                                    {"reactions", reactions_json(message)},
                                    {"deleted", message.deleted.has_value()},
                                    {"unsupported", unrenderable},
                            };
                            const auto state_input =
                                    sc_native::send_state_input_from(message, is_self_message(message));
                            sc_native::annotate_incoming_send_state(row, state_input);
                            std::size_t row_bytes = row.dump().size() + 2;
                            if (packed.empty() && budget_used + row_bytes > kBudgetLimit) {
                                row["text"] = truncate_utf8(body, 4096);
                                row_bytes = row.dump().size() + 2;
                            }
                            if (!packed.empty() && budget_used + row_bytes > kBudgetLimit) {
                                has_more = true;
                                break;
                            }
                            budget_used += row_bytes;
                            packed.push_back(std::move(row));
                        }
                        std::reverse(packed.begin(), packed.end());
                        nlohmann::json items = nlohmann::json::array();
                        for (auto& row : packed) {
                            items.push_back(std::move(row));
                        }
                        result["ok"] = true;
                        result["found"] = true;
                        result["unread"] = chat->unread();
                        result["hasMore"] = has_more;
                        result["messages"] = std::move(items);
                    } else {
                        result["ok"] = true;
                        result["found"] = false;
                    }
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "search") {
                const std::string id = command.value("id", "");
                const std::string raw_query = command.value("query", "");
                int limit = command.value("limit", 40);
                if (limit < 1) {
                    limit = 1;
                }
                if (limit > 60) {
                    limit = 60;
                }
                auto to_lower_ascii = [](std::string_view input) {
                    std::string out;
                    out.reserve(input.size());
                    for (unsigned char ch : input) {
                        out.push_back(static_cast<char>(std::tolower(ch)));
                    }
                    return out;
                };
                std::string needle = to_lower_ascii(single_line(raw_query));
                while (!needle.empty() && needle.front() == ' ') {
                    needle.erase(needle.begin());
                }
                while (!needle.empty() && needle.back() == ' ') {
                    needle.pop_back();
                }
                nlohmann::json result = {
                        {"e", "search_results"},
                        {"id", id},
                        {"query", raw_query},
                        {"ok", false},
                        {"hits", nlohmann::json::array()},
                };
                try {
                    if (!needle.empty()) {
                        struct HitRow {
                            int64_t sent_at;
                            std::string chat_id;
                            int64_t library_id;
                            std::string text;
                        };
                        std::vector<HitRow> found;
                        std::unordered_set<std::string> visited_chats;
                        auto scan_chats = [&](auto chats) {
                            for (auto& chat : chats) {
                                if (chat.id().type() != session::client::ConversationId::Type::dm) {
                                    continue;
                                }
                                const auto* dm = chat.dm();
                                if (dm && dm->blocked) {
                                    continue;
                                }
                                const std::string cid = chat.id().to_string();
                                if (!visited_chats.insert(cid).second) {
                                    continue;
                                }
                                auto batch = chat.messages(200, std::nullopt, session::await);
                                for (const auto& message : batch) {
                                    if (message.deleted.has_value()) {
                                        continue;
                                    }
                                    const std::string plain = single_line(message.body);
                                    bool matched = !plain.empty()
                                            && to_lower_ascii(plain).find(needle) != std::string::npos;
                                    std::string snippet = plain;
                                    if (!matched) {
                                        for (const auto& file : message.attachments) {
                                            const std::string fname = file.filename.value_or("");
                                            if (!fname.empty()
                                                && to_lower_ascii(fname).find(needle) != std::string::npos) {
                                                matched = true;
                                                if (snippet.empty()) {
                                                    snippet = fname;
                                                }
                                                break;
                                            }
                                        }
                                    }
                                    if (!matched) {
                                        continue;
                                    }
                                    found.push_back(HitRow{
                                            session::epoch_ms(message.timestamp),
                                            cid,
                                            message.id,
                                            truncate_utf8(snippet, 200),
                                    });
                                }
                            }
                        };
                        scan_chats(client.conversations(session::await));
                        scan_chats(client.message_requests(session::await));
                        std::sort(found.begin(), found.end(), [](const HitRow& a, const HitRow& b) {
                            return a.sent_at > b.sent_at;
                        });
                        nlohmann::json hits = nlohmann::json::array();
                        std::size_t budget_used = 256;
                        constexpr std::size_t kBudgetLimit = kMaxFrameBytes - 512;
                        for (const auto& h : found) {
                            if (static_cast<int>(hits.size()) >= limit) {
                                break;
                            }
                            nlohmann::json item = {
                                    {"chatId", h.chat_id},
                                    {"libraryId", h.library_id},
                                    {"sentAt", h.sent_at},
                                    {"text", h.text},
                            };
                            const std::size_t item_bytes = item.dump().size() + 2;
                            if (budget_used + item_bytes > kBudgetLimit) {
                                break;
                            }
                            budget_used += item_bytes;
                            hits.push_back(std::move(item));
                        }
                        result["hits"] = std::move(hits);
                    }
                    result["ok"] = true;
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "convo") {
                nlohmann::json result = {{"e", "convo"}, {"id", command.value("id", "")}, {"ok", false}};
                try {
                    auto parsed = session::client::ConversationId::parse(command.value("who", ""));
                    auto found = client.conversation(parsed, session::await);
                    if (found) {
                        const std::string kind = command.value("kind", "");
                        if (kind == "priority") {
                            found->set_priority(command.value("priority", 0), session::await);
                        } else if (kind == "mute") {
                            const auto until = std::chrono::sys_seconds{std::chrono::seconds{command.value("until", static_cast<int64_t>(0))}};
                            found->set_mute_until(until, session::await);
                        } else if (kind == "expiry") {
                            const std::string mode = command.value("mode", "off");
                            auto exp = session::config::expiration_mode::none;
                            if (mode == "after-send") {
                                exp = session::config::expiration_mode::after_send;
                            } else if (mode == "after-read") {
                                exp = session::config::expiration_mode::after_read;
                            }
                            found->set_expiry(exp, std::chrono::seconds{command.value("seconds", static_cast<int64_t>(0))}, session::await);
                        }
                        if (auto again = client.conversation(parsed, session::await)) {
                            result = convo_frame(*again, command.value("id", ""));
                        }
                        if (kind == "expiry") {
                            // Contacts config reaches our other devices. An empty message carries
                            // the same timer, including Off, to the person we talk to. An empty
                            // body is not drawn.
                            try {
                                session::client::OutgoingMessage update;
                                client.send_message(parsed, std::move(update), session::await);
                                result["synced"] = true;
                            } catch (const std::exception& sync_error) {
                                result["synced"] = false;
                                result["syncError"] = sync_error.what();
                            }
                        }
                    }
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "shutdown") {
                serve_stop = 1;
                break;
            }
            if (command.value("c", "") == "reconcile") {
                const std::string id = command.value("id", "");
                const auto library_id = command.value("libraryId", static_cast<int64_t>(-1));
                nlohmann::json result = {
                        {"e", "send"},
                        {"id", id},
                        {"accepted", false},
                        {"unknown", true},
                        {"state", "unknown"},
                        {"libraryId", library_id},
                };
                try {
                    auto msg = client.message(library_id, session::await);
                    std::optional<sc_native::SendStateInput> input;
                    if (msg) {
                        input = sc_native::send_state_input_from(*msg, is_self_message(*msg));
                    }
                    const auto plan = sc_native::format_reconcile_result(id, library_id, input);
                    if (plan.kick_sync) {
                        try {
                            client.sync_delivered(library_id, session::await);
                        } catch (...) {
                        }
                    }
                    result = plan.frame;
                } catch (...) {
                    result["state"] = "unknown";
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "block" || command.value("c", "") == "forget" || command.value("c", "") == "hide") {
                const std::string id = command.value("id", "");
                const std::string who = command.value("who", "");
                nlohmann::json result = {{"e", "contact"}, {"id", id}, {"ok", false}};
                try {
                    auto parsed = session::client::ConversationId::parse(who);
                    if (command.value("c", "") == "block") {
                        const bool blocked_now = command.value("blocked", false);
                        client.set_blocked(parsed, blocked_now, session::await);
                        const int64_t at = command.value("at", static_cast<int64_t>(0));
                        write_block_windows(client, parsed.to_string(), blocked_now, at);
                        remember_blocked(parsed.to_string(), blocked_now);
                        bool blocked = false;
                        if (auto found = client.conversation(parsed, session::await)) {
                            if (auto* dm = found->dm()) {
                                blocked = dm->blocked;
                            }
                        }
                        result["ok"] = true;
                        result["blocked"] = blocked;
                    } else if (command.value("c", "") == "hide") {
                        if (auto dm = client.dm(parsed, session::await)) {
                            dm->set_priority(-1, session::await);
                            write_forget_before(client, parsed.to_string(), command.value("at", static_cast<int64_t>(0)));
                            clear_local_reactions(parsed.to_string());
                            result["ok"] = true;
                            result["hidden"] = true;
                        } else {
                            // A conversation that was removed at the start is read back from the
                            // swarm a moment later. The caller asks again instead of giving up.
                            result["missing"] = true;
                            result["error"] = "the client holds no conversation with this contact yet";
                        }
                    } else {
                        // Match Session Desktop's Delete Contact: remove the contact from synced
                        // Contacts config and delete the local conversation + cascaded messages and
                        // exclusive cached attachment blobs, without deleting swarm messages.
                        const std::string target_hex = parsed.to_string();
                        if (target_hex == client.core.globals.session_id_hex()) {
                            throw std::invalid_argument("cannot forget your own account");
                        }
                        auto sid = parsed.session_id();
                        std::vector<std::pair<int64_t, std::string>> cached_files;
                        try {
                            auto conn = client.core.database().conn();
                            for (auto [cid, cname] : conn.prepared_results<int64_t, std::string>(
                                    R"(SELECT DISTINCT ac.id, ac.name
                                       FROM attachment_cache ac
                                       JOIN message_attachments ma ON ma.cached = ac.id
                                       JOIN messages m ON m.id = ma.message
                                       JOIN conversations cv ON cv.id = m.conversation
                                       JOIN accounts a ON a.id = cv.dm
                                       WHERE a.session_id = ?1
                                         AND NOT EXISTS (
                                             SELECT 1 FROM message_attachments ma2
                                             JOIN messages m2 ON m2.id = ma2.message
                                             WHERE ma2.cached = ac.id AND m2.conversation != cv.id
                                         ))",
                                    sid)) {
                                cached_files.emplace_back(cid, std::move(cname));
                            }
                        } catch (...) {
                        }
                        if (auto dm = client.dm(parsed, session::await)) {
                            dm->delete_contact(session::await);
                        } else {
                            {
                                auto conn = client.core.database().conn();
                                auto tx = conn.begin_immediate();
                                if (auto acc = conn.prepared_maybe_get<int64_t>(
                                        "SELECT id FROM accounts WHERE session_id = ?", sid)) {
                                    conn.prepared_exec("DELETE FROM contacts WHERE account = ?", *acc);
                                    conn.prepared_exec("DELETE FROM conversations WHERE dm = ?", *acc);
                                }
                                tx.commit();
                            }
                            client.core.call_get([&] {
                                client.core.configs.contacts().erase(target_hex);
                            });
                            emit_frame({{"e", "removed"}, {"from", target_hex}});
                        }
                        if (!cached_files.empty()) {
                            try {
                                auto conn = client.core.database().conn();
                                auto tx = conn.begin_immediate();
                                for (const auto& [cid, _] : cached_files) {
                                    conn.prepared_exec(
                                            "DELETE FROM attachment_cache WHERE id = ?1 "
                                            "AND NOT EXISTS (SELECT 1 FROM message_attachments WHERE cached = ?1)",
                                            cid);
                                }
                                tx.commit();
                            } catch (...) {
                            }
                            const fs::path cache_dir = db_path.parent_path() / "attachment-cache";
                            std::error_code ec;
                            for (const auto& [_, cname] : cached_files) {
                                if (!cname.empty() && cname.find('/') == std::string::npos
                                        && cname != "." && cname != "..") {
                                    fs::remove(cache_dir / cname, ec);
                                }
                            }
                        }
                        clear_contact_caches(target_hex);
                        result["ok"] = true;
                        result["forgotten"] = true;
                        result["removed"] = true;
                    }
                } catch (const std::exception& ex) {
                    result["ok"] = false;
                    result["error"] = ex.what();
                } catch (...) {
                    result["ok"] = false;
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "approve" || command.value("c", "") == "nickname" || command.value("c", "") == "read") {
                const std::string id = command.value("id", "");
                const std::string who = command.value("who", "");
                nlohmann::json result = {{"e", "contact"}, {"id", id}, {"ok", false}};
                try {
                    auto parsed = session::client::ConversationId::parse(who);
                    if (command.value("c", "") == "approve") {
                        auto sid = parsed.session_id();
                        // On Core's loop, as every other contacts write here is. Written from
                        // this thread, the flush that the accessor schedules could serialize
                        // the entry while it was being written, and the client stopped.
                        //
                        // The config is stored before the row. A row that is approved while the
                        // stored config has no entry is taken at the next start for a contact
                        // removed on another device, and its conversation is deleted with it.
                        client.core.call_get([&] {
                            client.core.configs.contacts().set_approved(parsed.to_string(), true);
                            client.core.configs.store_dumps();
                            auto conn = client.core.database().conn();
                            auto tx = conn.begin_immediate();
                            conn.prepared_exec(
                                    "INSERT INTO accounts (session_id) VALUES (?) ON CONFLICT(session_id) DO NOTHING",
                                    sid);
                            conn.prepared_exec(
                                    R"(
INSERT INTO contacts (account, approved)
SELECT id, 1 FROM accounts WHERE session_id = ?
ON CONFLICT(account) DO UPDATE SET approved = 1
)",
                                    sid);
                            tx.commit();
                        });
                        remember_blocked(parsed.to_string(), false);
                        try {
                            SessionProtos::Content content;
                            fill_request_response(content, client);
                            const auto now = session::clock_now_ms();
                            if (!content.has_sigtimestamp()) {
                                content.set_sigtimestamp(static_cast<uint64_t>(session::epoch_ms(now)));
                            }
                            const auto bytes = content.SerializeAsString();
                            client.send_request_response(
                                    sid,
                                    std::as_bytes(std::span{bytes}),
                                    now);
                            result["response"] = true;
                        } catch (...) {
                            result["response"] = false;
                        }
                        result["ok"] = true;
                        result["approved"] = true;
                        emit_frame({
                                {"e", "convo"},
                                {"from", parsed.to_string()},
                                {"priority", 0},
                                {"request", false},
                                {"approved", true},
                                {"ok", true},
                        });
                    } else if (command.value("c", "") == "nickname") {
                        if (auto dm = client.dm(parsed, session::await)) {
                            dm->set_nickname(command.value("name", ""), session::await);
                            result["ok"] = true;
                        }
                    } else if (auto found = client.conversation(parsed, session::await)) {
                        found->mark_read(session::await);
                        names_dirty = true;
                        emit_frame({{"e", "read"}, {"from", parsed.to_string()}, {"unread", 0}});
                        result["ok"] = true;
                        result["read"] = true;
                    }
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "rename") {
                const std::string name = command.value("name", "");
                nlohmann::json result = {{"e", "profile"}, {"id", command.value("id", "")}, {"ok", false}};
                try {
                    client.set_display_name(name, session::await);
                    result["ok"] = true;
                    result["name"] = client.display_name(session::await);
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "lookup") {
                nlohmann::json result = {{"e", "contact"}, {"id", command.value("id", "")}, {"ok", false}};
                try {
                    auto parsed = session::client::ConversationId::parse(command.value("who", ""));
                    bool blocked = false;
                    if (auto found = client.conversation(parsed, session::await)) {
                        if (auto* dm = found->dm()) {
                            blocked = dm->blocked;
                        }
                    }
                    result["ok"] = true;
                    result["blocked"] = blocked;
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "devices") {
                nlohmann::json list = nlohmann::json::array();
                nlohmann::json frame = {{"e", "devices"}, {"id", command.value("id", "")}, {"ok", false}};
                auto state_name = [](session::core::device::State st) -> const char* {
                    using S = session::core::device::State;
                    switch (st) {
                        case S::Registered: return "registered";
                        case S::Pending: return "pending";
                        case S::Kicked: return "kicked";
                        case S::Unregistered: return "unregistered";
                    }
                    return "unregistered";
                };
                auto version_str = [](const std::array<int, 3>& v) -> std::string {
                    if (v[0] == 0 && v[1] == 0 && v[2] == 0) {
                        return {};
                    }
                    return std::to_string(v[0]) + "." + std::to_string(v[1]) + "." + std::to_string(v[2]);
                };
                try {
                    const auto self = client.core.devices.device_info(session::await);
                    const std::string self_id = hex_span(self.first.id);
                    const auto map = client.core.devices.devices(true, true, false);
                    bool saw_self = false;
                    for (const auto& [raw, info] : map) {
                        const std::string id = hex_span(raw);
                        if (id == self_id) {
                            saw_self = true;
                        }
                        list.push_back({
                                {"id", id},
                                {"type", std::string(info.encoded_type())},
                                {"description", info.description},
                                {"version", version_str(info.version)},
                                {"current", id == self_id},
                                {"state", state_name(info.state)},
                                {"timestamp", info.timestamp.time_since_epoch().count()},
                        });
                    }
                    if (!saw_self && !self_id.empty()) {
                        list.push_back({
                                {"id", self_id},
                                {"type", std::string(self.first.encoded_type())},
                                {"description", self.first.description},
                                {"version", version_str(self.first.version)},
                                {"current", true},
                                {"state", self.second ? "registered" : state_name(self.first.state)},
                                {"timestamp", self.first.timestamp.time_since_epoch().count()},
                        });
                    }
                    frame["ok"] = true;
                    frame["devices"] = list;
                } catch (const std::exception& ex) {
                    frame["error"] = ex.what();
                }
                emit_frame(frame);
                continue;
            }
            if (command.value("c", "") == "resolve_ons") {
                const std::string id = command.value("id", "");
                const std::string raw_name = command.value("name", "");
                const std::string lower = validate_ons_name(raw_name);
                if (lower.empty()) {
                    emit_frame({{"e", "ons"}, {"id", id}, {"name", raw_name}, {"ok", false}, {"error", "Invalid Session Username."}});
                    continue;
                }
                auto* net = client.core.call_get([&client] { return client.core.network(); });
                if (!net) {
                    emit_frame({{"e", "ons"}, {"id", id}, {"name", lower}, {"ok", false}, {"error", "Could not reach the Session network."}});
                    continue;
                }
                std::array<std::byte, 32> name_hash{};
                session::hash::blake2b(name_hash, lower);
                const std::string hash_b64 = oxenc::to_base64(name_hash.begin(), name_hash.end());
                const std::string req_str = nlohmann::json{
                        {"endpoint", "ons_resolve"},
                        {"params", {{"type", 0}, {"name_hash", hash_b64}}},
                }.dump();
                std::vector<std::byte> req_body(req_str.size());
                std::memcpy(req_body.data(), req_str.data(), req_str.size());

                const auto wait = std::make_shared<OwnedWait>();
                struct OnsAttempt {
                    session::network::Network* net = nullptr;
                    std::string lower;
                    std::vector<std::byte> body;
                    std::vector<session::network::service_node> nodes;
                    std::size_t index = 0;
                    std::shared_ptr<OwnedWait> wait;

                    void finish(bool ok, std::string text, std::string err) {
                        std::lock_guard<std::mutex> lock(wait->mu);
                        if (wait->ignored || wait->finished) {
                            return;
                        }
                        wait->ok = ok;
                        wait->text = std::move(text);
                        wait->error = std::move(err);
                        wait->finished = true;
                        wait->cv.notify_one();
                    }
                    void try_next(const std::shared_ptr<OnsAttempt>& self) {
                        if (index >= nodes.size()) {
                            finish(false, {}, "Could not reach the Session network.");
                            return;
                        }
                        const auto node = nodes[index++];
                        session::network::Request req{
                                session::network::network_destination{node},
                                std::string{"oxend_request"},
                                body,
                                session::network::RequestCategory::standard_small,
                                8s,
                                8s};
                        net->send_request(std::move(req), [self](
                                bool success,
                                bool timeout,
                                int16_t status_code,
                                std::vector<std::pair<std::string, std::string>>,
                                std::optional<std::string> response) {
                            if (success && !timeout && status_code == 200 && response) {
                                std::string sid;
                                std::string err;
                                if (parse_and_decrypt_ons(self->lower, *response, sid, err)) {
                                    self->finish(true, std::move(sid), {});
                                } else {
                                    self->finish(false, {}, std::move(err));
                                }
                                return;
                            }
                            self->try_next(self);
                        });
                    }
                };
                auto attempt = std::make_shared<OnsAttempt>();
                attempt->net = net;
                attempt->lower = lower;
                attempt->body = std::move(req_body);
                attempt->wait = wait;
                net->get_random_nodes(3, [attempt](std::vector<session::network::service_node> nodes) {
                    if (nodes.empty()) {
                        attempt->finish(false, {}, "Could not reach the Session network.");
                        return;
                    }
                    attempt->nodes = std::move(nodes);
                    attempt->try_next(attempt);
                });
                spawn_async_wait(wait, [id, lower](const std::shared_ptr<OwnedWait>& w) {
                    nlohmann::json result = {{"e", "ons"}, {"id", id}, {"name", lower}, {"ok", false}};
                    if (wait_for_owned(w, 20s)) {
                        result["ok"] = w->ok;
                        if (w->ok) {
                            result["sessionId"] = w->text;
                        } else {
                            result["error"] = w->error.empty() ? "Session Username not found." : w->error;
                        }
                    } else {
                        result["error"] = "Timed out looking up Session Username.";
                    }
                    return result;
                });
                continue;
            }
            if (command.value("c", "") == "save") {
                const std::string id = command.value("id", "");
                try {
                    const auto message_id = command.value("messageId", static_cast<int64_t>(0));
                    const auto index = command.value("index", static_cast<size_t>(0));
                    const fs::path dest{command.value("dest", "")};
                    fs::create_directories(dest.parent_path());
                    const auto wait = std::make_shared<OwnedWait>();
                    client.save_attachment(message_id, index, dest, [](const session::client::AttachmentProgress&) {},
                            [wait](auto saved) {
                                std::lock_guard<std::mutex> lock(wait->mu);
                                if (wait->ignored || wait->finished) {
                                    return;
                                }
                                if (saved) {
                                    wait->ok = true;
                                    wait->text = saved->string();
                                } else {
                                    wait->error = saved.error().message;
                                }
                                wait->finished = true;
                                wait->cv.notify_one();
                            }, false, false);
                    spawn_async_wait(wait, [id](const std::shared_ptr<OwnedWait>& w) {
                        nlohmann::json result = {{"e", "file"}, {"id", id}, {"ok", false}};
                        if (wait_for_owned(w)) {
                            result["ok"] = w->ok;
                            result["path"] = w->text;
                            result["error"] = w->error;
                        } else {
                            result["error"] = "Timed out waiting for attachment.";
                        }
                        return result;
                    });
                } catch (const std::exception& ex) {
                    emit_frame({{"e", "file"}, {"id", id}, {"ok", false}, {"error", ex.what()}});
                }
                continue;
            }
            if (command.value("c", "") == "delete") {
                const int64_t library_id = command.value("libraryId", 0);
                const bool everywhere = command.value("everywhere", false);
                bool ok = false;
                try {
                    ok = everywhere
                            ? client.delete_message_everywhere(library_id, session::await)
                            : client.delete_message(library_id, session::await);
                } catch (...) {
                    ok = false;
                }
                emit_frame({{"e", "file"}, {"id", command.value("id", "")}, {"ok", ok}});
                continue;
            }
            if (command.value("c", "") == "react") {
                const std::string id = command.value("id", "");
                const std::string who = command.value("who", "");
                const int64_t library_id = command.value("libraryId", static_cast<int64_t>(0));
                const std::string emoji = command.value("emoji", "");
                const bool remove = command.value("remove", false);
                nlohmann::json result = {{"e", "react"}, {"id", id}, {"ok", false}};
                try {
                    auto parsed = session::client::ConversationId::parse(who);
                    if (auto chat = client.conversation(parsed, session::await)) {
                        if (auto ev = chat->react(library_id, emoji, remove, session::await)) {
                            apply_reaction_event(*ev, true);
                            result["ok"] = true;
                            if (serving && library_id > 0) {
                                emit_frame({
                                        {"e", "reactions"},
                                        {"chat", ev->conversation.to_string()},
                                        {"libraryId", library_id},
                                        {"reactions",
                                         reactions_json_for_target(
                                                 ev->conversation.to_string(),
                                                 hex_bytes(ev->target_author),
                                                 ev->target_timestamp,
                                                 ev->target_msgid)},
                                });
                            }
                        }
                    } else {
                        result["error"] = "conversation not found";
                    }
                } catch (const std::exception& ex) {
                    result["error"] = ex.what();
                } catch (...) {
                }
                emit_frame(result);
                continue;
            }
            if (command.value("c", "") == "set_photo") {
                const std::string id = command.value("id", "");
                const std::string raw_path = command.value("path", "");
                try {
                    const fs::path src{raw_path};
                    std::error_code ec;
                    const auto st = fs::symlink_status(src, ec);
                    if (ec || !fs::is_regular_file(st)) {
                        emit_frame({{"e", "photo_set"}, {"id", id}, {"ok", false}, {"error", "Choose an image file (PNG, JPEG, WebP, or GIF)."}});
                        continue;
                    }
                    const auto fsize = fs::file_size(src, ec);
                    if (ec || fsize == 0 || fsize > 4 * 1024 * 1024) {
                        emit_frame({{"e", "photo_set"}, {"id", id}, {"ok", false}, {"error", "Profile photo must be between 1 byte and 4 MB."}});
                        continue;
                    }
                    std::ifstream in(src, std::ios::binary);
                    std::vector<std::byte> img_bytes(static_cast<std::size_t>(fsize));
                    in.read(reinterpret_cast<char*>(img_bytes.data()), static_cast<std::streamsize>(img_bytes.size()));
                    if (static_cast<std::size_t>(in.gcount()) != img_bytes.size()) {
                        emit_frame({{"e", "photo_set"}, {"id", id}, {"ok", false}, {"error", "Could not read profile photo file."}});
                        continue;
                    }
                    const std::string ext = avatar_ext_for(img_bytes);
                    if (ext.empty()) {
                        emit_frame({{"e", "photo_set"}, {"id", id}, {"ok", false}, {"error", "Unsupported image format. Use PNG, JPEG, WebP, or GIF."}});
                        continue;
                    }
                    auto* net = client.core.network();
                    if (!net) {
                        emit_frame({{"e", "photo_set"}, {"id", id}, {"ok", false}, {"error", "Network is offline."}});
                        continue;
                    }
                    const auto wait = std::make_shared<OwnedWait>();
                    session::network::FileUploadRequest req;
                    req.file = src;
                    req.domain = session::attachment::Domain::PROFILE_PIC;
                    req.allow_large = false;
                    req.request_timeout = 30s;
                    req.overall_timeout = 60s;
                    const auto fs_cfg = net->file_server_config;
                    const fs::path cache_dir = display_cache(db_path);
                    req.on_complete = [&client, wait, fs_cfg, img_bytes = std::move(img_bytes), ext, self_hex, cache_dir](
                                              std::variant<std::pair<session::network::file_metadata, session::cleared_b32>, int16_t> result,
                                              bool timeout) {
                        std::string err;
                        std::string cached_path;
                        bool uploaded = false;
                        if (timeout) {
                            err = "Profile photo upload timed out.";
                        } else if (const auto* status = std::get_if<int16_t>(&result)) {
                            err = "Profile photo upload failed (HTTP " + std::to_string(*status) + ").";
                        } else {
                            try {
                                const auto& [meta, key] = std::get<0>(result);
                                const auto url = session::network::file_server::generate_download_url(
                                        meta.id, fs_cfg, /*stream_encrypted=*/true);
                                client.core.call_get([&client, &url, &key] {
                                    client.core.configs.user_profile().set_profile_pic(url, key);
                                });
                                const fs::path dest = cache_dir / ("avatar-" + self_hex + ext);
                                if (write_display_file(dest, img_bytes)) {
                                    remove_avatar_files(self_hex, ext);
                                    cached_path = dest.string();
                                    std::lock_guard<std::mutex> lock(avatar_mu);
                                    avatar_cached.insert_or_assign(self_hex, std::make_pair(url, cached_path));
                                }
                                uploaded = true;
                            } catch (const std::exception& ex) {
                                err = ex.what();
                            }
                        }
                        std::lock_guard<std::mutex> lock(wait->mu);
                        if (!wait->ignored && !wait->finished) {
                            wait->ok = uploaded;
                            wait->text = std::move(cached_path);
                            wait->error = std::move(err);
                            wait->finished = true;
                            wait->cv.notify_one();
                        }
                    };
                    auto seed_access = client.core.globals.account_seed();
                    net->upload_file(std::move(req), seed_access.seed());
                    spawn_async_wait(wait, [id](const std::shared_ptr<OwnedWait>& w) {
                        nlohmann::json res = {{"e", "photo_set"}, {"id", id}, {"ok", false}};
                        if (wait_for_owned(w)) {
                            res["ok"] = w->ok;
                            res["hasPhoto"] = w->ok;
                            if (w->ok && !w->text.empty()) {
                                res["photoPath"] = w->text;
                            }
                            if (!w->error.empty()) {
                                res["error"] = w->error;
                            }
                        } else {
                            res["error"] = "Profile photo upload timed out.";
                        }
                        return res;
                    });
                } catch (const std::exception& ex) {
                    emit_frame({{"e", "photo_set"}, {"id", id}, {"ok", false}, {"error", ex.what()}});
                }
                continue;
            }
            if (command.value("c", "") == "set_kv") {
                const std::string key = command.value("key", "");
                const std::string value = command.value("value", "");
                if (!key.empty() && key.size() <= 64 && value.size() <= 60 * 1024) {
                    try {
                        const std::string full_key = "s05.ui." + key;
                        if (value.empty()) {
                            client.core.globals.erase(full_key);
                        } else {
                            client.core.globals.set(full_key, value);
                        }
                    } catch (...) {
                    }
                }
                continue;
            }
            if (command.value("c", "") == "reveal_mnemonic") {
                const std::string id = command.value("id", "");
                nlohmann::json res = {{"e", "mnemonic"}, {"id", id}, {"ok", false}};
                try {
                    auto mnem = client.core.globals.seed_mnemonic();
                    std::string words;
                    for (auto w : mnem.open()) {
                        if (!words.empty()) {
                            words.push_back(' ');
                        }
                        words.append(w.data(), w.size());
                    }
                    res["ok"] = true;
                    res["words"] = words;
                    sodium_memzero(words.data(), words.size());
                } catch (const std::exception& ex) {
                    res["error"] = ex.what();
                }
                emit_frame(res);
                continue;
            }
            if (command.value("c", "") == "remove_photo") {
                const std::string id = command.value("id", "");
                nlohmann::json res = {{"e", "photo_set"}, {"id", id}, {"ok", false}, {"hasPhoto", false}};
                try {
                    client.core.call_get([&client] {
                        client.core.configs.user_profile().set_profile_pic("", {});
                    });
                    remove_avatar_files(self_hex);
                    std::error_code ec;
                    fs::remove(display_cache(db_path) / "profile-photo", ec);
                    res["ok"] = true;
                    res["hasPhoto"] = false;
                } catch (const std::exception& ex) {
                    res["error"] = ex.what();
                }
                emit_frame(res);
                continue;
            }
            if (command.value("c", "") == "delete_account_network") {
                const std::string id = command.value("id", "");
                try {
                    auto* net = client.core.network();
                    if (!net) {
                        emit_frame({{"e", "account_deleted"}, {"id", id}, {"ok", false}, {"error", "Network is offline."}});
                        continue;
                    }
                    const int64_t ts_ms = session::epoch_ms(session::clock_now_ms());
                    const std::string to_sign = "delete_allall" + std::to_string(ts_ms);
                    std::array<unsigned char, crypto_sign_BYTES> sig{};
                    {
                        auto seed_access = client.core.globals.account_seed();
                        auto ed_sk = seed_access.ed25519_secret();
                        crypto_sign_detached(
                                sig.data(),
                                nullptr,
                                reinterpret_cast<const unsigned char*>(to_sign.data()),
                                to_sign.size(),
                                reinterpret_cast<const unsigned char*>(ed_sk.data()));
                    }
                    const std::string sig_b64 = oxenc::to_base64(
                            std::string_view{reinterpret_cast<const char*>(sig.data()), sig.size()});
                    nlohmann::json params = {
                            {"pubkey", client.core.globals.session_id_hex()},
                            {"pubkey_ed25519", client.core.globals.pubkey_ed25519().hex()},
                            {"namespace", "all"},
                            {"timestamp", ts_ms},
                            {"signature", sig_b64},
                    };
                    const std::string body_str = params.dump();
                    std::vector<std::byte> body(body_str.size());
                    std::memcpy(body.data(), body_str.data(), body_str.size());

                    const auto swarm_pk = client.core.globals.pubkey_x25519();
                    const auto wait = std::make_shared<OwnedWait>();
                    net->get_swarm(
                            swarm_pk,
                            false,
                            [net, wait, swarm_pk, body = std::move(body)](
                                    session::network::swarm::swarm_id_t,
                                    std::vector<session::network::service_node> swarm) mutable {
                                auto finish = [wait](bool ok, std::string err) {
                                    std::lock_guard<std::mutex> lock(wait->mu);
                                    if (!wait->ignored && !wait->finished) {
                                        wait->ok = ok;
                                        wait->error = std::move(err);
                                        wait->finished = true;
                                        wait->cv.notify_one();
                                    }
                                };
                                if (swarm.empty()) {
                                    finish(false, "Could not reach your account swarm.");
                                    return;
                                }
                                struct SweepState {
                                    std::vector<session::network::service_node> nodes;
                                    std::size_t idx = 0;
                                    std::vector<std::byte> body;
                                    session::network::x25519_pubkey swarm_pk;
                                    std::string last_error;
                                };
                                auto st = std::make_shared<SweepState>();
                                st->nodes = std::move(swarm);
                                st->body = std::move(body);
                                st->swarm_pk = swarm_pk;
                                auto step = std::make_shared<std::function<void()>>();
                                *step = [net, st, step, finish]() {
                                    if (st->idx >= st->nodes.size()) {
                                        *step = nullptr;
                                        finish(
                                                false,
                                                st->last_error.empty()
                                                        ? "Could not clear data on your swarm."
                                                        : st->last_error);
                                        return;
                                    }
                                    const auto node = st->nodes[st->idx++];
                                    session::network::Request req{
                                            node,
                                            "delete_all",
                                            st->body,
                                            session::network::RequestCategory::standard_small,
                                            10s};
                                    req.swarm_pubkeys = {st->swarm_pk};
                                    req.overall_timeout = 30s;
                                    net->send_request(
                                            std::move(req),
                                            [st, step, finish](
                                                    bool success,
                                                    bool timeout,
                                                    int16_t status_code,
                                                    std::vector<std::pair<std::string, std::string>>,
                                                    std::optional<std::string> response) {
                                                if (success && status_code == 200) {
                                                    bool accepted = true;
                                                    if (response && !response->empty()) {
                                                        try {
                                                            const auto parsed = nlohmann::json::parse(*response);
                                                            if (parsed.contains("swarm") && parsed["swarm"].is_object()
                                                                    && !parsed["swarm"].empty()) {
                                                                accepted = false;
                                                                for (const auto& [k, v] : parsed["swarm"].items()) {
                                                                    (void)k;
                                                                    if (v.is_object() && !v.value("failed", false)) {
                                                                        accepted = true;
                                                                        break;
                                                                    }
                                                                }
                                                            }
                                                        } catch (...) {
                                                        }
                                                    }
                                                    if (accepted) {
                                                        *step = nullptr;
                                                        finish(true, {});
                                                        return;
                                                    }
                                                    st->last_error = "Swarm rejected network deletion.";
                                                } else if (timeout) {
                                                    st->last_error = "Swarm delete request timed out.";
                                                } else {
                                                    st->last_error = "Swarm delete failed (HTTP " + std::to_string(status_code) + ").";
                                                }
                                                if (*step) {
                                                    (*step)();
                                                }
                                            });
                                };
                                (*step)();
                            });
                    spawn_async_wait(wait, [id](const std::shared_ptr<OwnedWait>& w) {
                        nlohmann::json res = {{"e", "account_deleted"}, {"id", id}, {"ok", false}};
                        if (wait_for_owned(w)) {
                            res["ok"] = w->ok;
                            if (!w->error.empty()) {
                                res["error"] = w->error;
                            }
                        } else {
                            res["error"] = "Network account deletion timed out.";
                        }
                        return res;
                    });
                } catch (const std::exception& ex) {
                    emit_frame({{"e", "account_deleted"}, {"id", id}, {"ok", false}, {"error", ex.what()}});
                }
                continue;
            }
            if (command.value("c", "") == "typing") {
                const std::string who = command.value("who", "");
                const bool typing = command.value("typing", false);
                try {
                    auto parsed = session::client::ConversationId::parse(who);
                    if (parsed.type() == session::client::ConversationId::Type::dm
                            && parsed.to_string() != client.core.globals.session_id_hex()
                            && !sender_blocked(parsed.to_string())
                            && !known_request(parsed.to_string())) {
                        const auto now = std::chrono::time_point_cast<std::chrono::milliseconds>(
                                std::chrono::system_clock::now());
                        SessionProtos::Content content;
                        auto* tm = content.mutable_typingmessage();
                        tm->set_timestamp(static_cast<uint64_t>(session::epoch_ms(now)));
                        tm->set_action(typing ? SessionProtos::TypingMessage::STARTED
                                              : SessionProtos::TypingMessage::STOPPED);
                        content.set_sigtimestamp(static_cast<uint64_t>(session::epoch_ms(now)));
                        const std::string wire = content.SerializeAsString();
                        const std::span<const std::byte> bytes{
                                reinterpret_cast<const std::byte*>(wire.data()), wire.size()};
                        client.core.send_dm(parsed.session_id(), bytes, now, std::nullopt, 20s);
                    }
                } catch (...) {
                }
                continue;
            }
            if (command.value("c", "") == "read_receipt") {
                const std::string id = command.value("id", "");
                const std::string who = command.value("who", "");
                bool sent = false;
                try {
                    auto parsed = session::client::ConversationId::parse(who);
                    if (parsed.type() == session::client::ConversationId::Type::dm
                            && parsed.to_string() != client.core.globals.session_id_hex()
                            && !sender_blocked(parsed.to_string())
                            && !known_request(parsed.to_string())
                            && command.contains("timestamps") && command["timestamps"].is_array()) {
                        const auto now = std::chrono::time_point_cast<std::chrono::milliseconds>(
                                std::chrono::system_clock::now());
                        SessionProtos::Content content;
                        auto* rm = content.mutable_receiptmessage();
                        rm->set_type(SessionProtos::ReceiptMessage::READ);
                        int count = 0;
                        for (const auto& entry : command["timestamps"]) {
                            if (count >= 64) {
                                break;
                            }
                            if (entry.is_number_integer()) {
                                const int64_t ts = entry.get<int64_t>();
                                if (ts > 0) {
                                    rm->add_timestamp(static_cast<uint64_t>(ts));
                                    ++count;
                                }
                            }
                        }
                        if (count > 0 && client.core.network() != nullptr) {
                            content.set_sigtimestamp(static_cast<uint64_t>(session::epoch_ms(now)));
                            const std::string wire = content.SerializeAsString();
                            const std::span<const std::byte> bytes{
                                    reinterpret_cast<const std::byte*>(wire.data()), wire.size()};
                            client.core.send_dm(parsed.session_id(), bytes, now);
                            sent = true;
                        }
                    }
                } catch (...) {
                }
                if (!id.empty()) {
                    emit_frame({{"e", "read_receipt_ack"}, {"id", id}, {"sent", sent}});
                }
                continue;
            }
            if (command.value("c", "") == "photo") {
                const std::string id = command.value("id", "");
                try {
                    if (!client.core.globals.have_account()) {
                        emit_frame({{"e", "photo"}, {"id", id}, {"ok", true}, {"none", true}});
                        continue;
                    }
                    const bool have_pic = client.core.call_get([&client] {
                        return static_cast<bool>(client.core.configs.user_profile().get_profile_pic());
                    });
                    if (!have_pic) {
                        emit_frame({{"e", "photo"}, {"id", id}, {"ok", true}, {"none", true}});
                        continue;
                    }
                    const auto me = session::client::ConversationId::dm(client.core.globals.session_id());
                    const auto wait = std::make_shared<OwnedWait>();
                    client.profile_picture(me, [wait](auto got) {
                        std::lock_guard<std::mutex> lock(wait->mu);
                        if (wait->ignored || wait->finished) {
                            return;
                        }
                        if (!got) {
                            wait->error = got.error().message;
                        } else if (*got) {
                            wait->picture = std::move(**got);
                        }
                        wait->finished = true;
                        wait->cv.notify_one();
                    });
                    const fs::path cache_dir = display_cache(db_path);
                    spawn_async_wait(wait, [id, cache_dir](const std::shared_ptr<OwnedWait>& w) {
                        nlohmann::json result = {{"e", "photo"}, {"id", id}, {"ok", false}};
                        const bool arrived = wait_for_owned(w);
                        const std::string error = arrived ? w->error : std::string{"Timed out."};
                        const auto bytes = arrived ? w->picture : std::optional<std::vector<std::byte>>{};
                        if (!error.empty()) {
                            result["error"] = error;
                        } else if (!bytes || bytes->empty() || bytes->size() > 4 * 1024 * 1024) {
                            result["ok"] = true;
                            result["none"] = true;
                        } else {
                            const fs::path path = cache_dir / "profile-photo";
                            if (!write_display_file(path, *bytes)) {
                                result["error"] = "The profile photo could not be stored.";
                            } else {
                                result["ok"] = true;
                                result["path"] = path.string();
                            }
                        }
                        return result;
                    });
                } catch (const std::exception& ex) {
                    emit_frame({{"e", "photo"}, {"id", id}, {"ok", false}, {"error", ex.what()}});
                }
                continue;
            }
            if (command.value("c", "") == "image") {
                const std::string id = command.value("id", "");
                try {
                    const auto message_id = command.value("messageId", static_cast<int64_t>(0));
                    const auto index = command.value("index", static_cast<size_t>(0));
                    const auto message = client.message(message_id, session::await);
                    if (!message || index >= message->attachments.size() || !image_attachment(message->attachments[index])) {
                        emit_frame({{"e", "image"}, {"id", id}, {"ok", true}, {"none", true}});
                        continue;
                    }
                    const auto size = message->attachments[index].size;
                    if (size && *size > 4 * 1024 * 1024) {
                        emit_frame({{"e", "image"}, {"id", id}, {"ok", true}, {"none", true}});
                        continue;
                    }
                    const auto wait = std::make_shared<OwnedWait>();
                    client.attachment_data(message_id, index, [](const session::client::AttachmentProgress&) {}, [wait](auto got) {
                        std::lock_guard<std::mutex> lock(wait->mu);
                        if (wait->ignored || wait->finished) {
                            return;
                        }
                        if (!got) {
                            wait->error = got.error().message;
                        } else {
                            wait->bytes = std::move(*got);
                        }
                        wait->finished = true;
                        wait->cv.notify_one();
                    });
                    const fs::path cache_dir = display_cache(db_path);
                    spawn_async_wait(wait, [id, message_id, index, cache_dir](const std::shared_ptr<OwnedWait>& w) {
                        nlohmann::json result = {{"e", "image"}, {"id", id}, {"ok", false}};
                        const bool arrived = wait_for_owned(w);
                        const std::string error = arrived ? w->error : std::string{"Timed out."};
                        const auto bytes = arrived ? w->bytes : std::vector<std::byte>{};
                        if (!error.empty()) {
                            result["error"] = error;
                        } else if (bytes.empty()) {
                            result["ok"] = true;
                            result["none"] = true;
                        } else {
                            const fs::path path = cache_dir / ("image-" + std::to_string(message_id) + "-" + std::to_string(index));
                            if (!write_display_file(path, bytes)) {
                                result["error"] = "The image could not be stored.";
                            } else {
                                result["ok"] = true;
                                result["path"] = path.string();
                            }
                        }
                        return result;
                    });
                } catch (const std::exception& ex) {
                    emit_frame({{"e", "image"}, {"id", id}, {"ok", false}, {"error", ex.what()}});
                }
                continue;
            }
            if (command.value("c", "") != "send") {
                continue;
            }
            const std::string id = command.value("id", "");
            const std::string to = command.value("to", "");
            const std::string text = command.value("text", "");
            const std::string path = command.value("path", "");
            const bool voice = command.value("voice", false);
            int64_t reply_to = 0;
            if (command.contains("replyTo") && command["replyTo"].is_number_integer()) {
                reply_to = command["replyTo"].get<int64_t>();
            }
            if (id.empty()) {
                continue;
            }
            if (finished.count(id)) {
                emit_frame(finished[id]);
                continue;
            }
            bool already_queued = false;
            for (const auto& [recipient, queue] : send_queues) {
                (void)recipient;
                for (const auto& existing : queue) {
                    if (existing.id == id) {
                        already_queued = true;
                    }
                }
            }
            if (already_queued) {
                continue;
            }
            nlohmann::json result = {{"e", "send"}, {"id", id}, {"accepted", false}, {"state", "failed"}};
            if ((text.empty() && path.empty()) || text.size() > 24 * 1024 || to.size() != 66) {
                result["state"] = "unsendable";
                remember_finished(id, result);
                emit_frame(result);
                continue;
            }
            if (!path.empty()) {
                std::error_code stat_error;
                const auto bytes = fs::file_size(path, stat_error);
                if (stat_error || !fs::is_regular_file(path) || bytes > 10 * 1024 * 1024) {
                    result["state"] = "unsendable";
                    result["error"] = stat_error ? "That file cannot be read." : "Files must be 10 MB or smaller.";
                    remember_finished(id, result);
                    emit_frame(result);
                    continue;
                }
            }
            PendingSend job;
            job.id = id;
            job.to = to;
            job.path = path;
            job.voice = voice;
            job.reply_to = reply_to;
            job.body = text.empty() ? fs::path(path).filename().string() : text;
            send_queues[to].push_back(std::move(job));
            pump_sends();
        }
        } catch (const std::exception&) {
            if (command.is_object() && command.value("c", "") == "send") {
                const std::string id = command.value("id", "");
                if (!id.empty() && !finished.count(id)) {
                    nlohmann::json failed = {
                            {"e", "send"},
                            {"id", id},
                            {"accepted", false},
                            {"unknown", false},
                            {"state", "failed"},
                    };
                    remember_finished(id, failed);
                    emit_frame(failed);
                }
            }
        }
    }
    join_async_workers();
    emit_frame({{"e", "bye"}});
    return 0;
}

// A hash means our swarm stored the sync copy. Only that column becomes sent.
// The recipient column stays as the recipient store left it. A recipient copy
// that is stored with no hash still needs its sync copy. A row with no hash stays as it is.
void resume_sync_copies(session::client::Client& client) {
    std::vector<int64_t> stored_ids;
    std::vector<int64_t> missing_ids;
    try {
        auto conn = client.core.database().conn();
        const int sent = static_cast<int>(session::client::SendState::sent);
        const int interrupted = static_cast<int>(session::client::SendState::interrupted);
        const int failed = static_cast<int>(session::client::SendState::failed);
        for (auto id : conn.prepared_results<int64_t>(
                     "SELECT id FROM messages WHERE outgoing = 1 AND swarm_hash IS NOT NULL "
                     "AND (sync_send_state IS NULL OR sync_send_state != ?)",
                     sent)) {
            stored_ids.push_back(id);
        }
        if (!stored_ids.empty()) {
            // The hash is our swarm's copy. It marks the sync column only.
            conn.prepared_exec(
                    "UPDATE messages SET sync_send_state = ? "
                    "WHERE outgoing = 1 AND swarm_hash IS NOT NULL "
                    "AND (sync_send_state IS NULL OR sync_send_state != ?)",
                    sent,
                    sent);
        }
        for (auto id : conn.prepared_results<int64_t>(
                     "SELECT id FROM messages WHERE outgoing = 1 AND send_state = ? "
                     "AND swarm_hash IS NULL AND sync_send_state IN (?, ?)",
                     sent,
                     interrupted,
                     failed)) {
            missing_ids.push_back(id);
        }
    } catch (...) {
        return;
    }
    for (auto id : stored_ids) {
        try {
            auto msg = client.message(id, session::await);
            if (msg && msg->outgoing) {
                print_incoming(*msg, false, {});
            }
        } catch (...) {
        }
    }
    for (auto id : missing_ids) {
        try {
            client.sync_delivered(id, session::await);
        } catch (...) {
        }
    }
}

}  // namespace

int run();

int main() {
    ::umask(0077);
    try {
        return run();
    } catch (const SQLite::Exception& ex) {
        std::cerr << "error: " << ex.what() << "\n";
        return 1;
    } catch (const std::exception& ex) {
        std::cerr << "error: " << ex.what() << "\n";
        return 1;
    }
}

int run() {
    if (sodium_init() < 0) {
        fail("sodium");
    }
    const char* db_text = std::getenv("S05_CLIENT_DB");
    if (!db_text || db_text[0] != '/') {
        fail("database-path");
    }
    const fs::path db_path{db_text};
    fs::create_directories(db_path.parent_path());
    auto key = read_db_key();
    auto restore_seed = read_optional_restore_seed();
    session::client::Client* live_client = nullptr;
    auto open_client = [&] {
        session::client::callbacks callbacks;
        callbacks.conversation_added = [](session::client::AnyConversation&& chat) {
            try {
                if (chat.id().type() == session::client::ConversationId::Type::dm) {
                    note_nick(chat);
                    emit_frame(convo_frame(chat));
                }
            } catch (...) {
            }
        };
        callbacks.conversation_updated = [](session::client::AnyConversation&& chat) {
            try {
                if (chat.id().type() == session::client::ConversationId::Type::dm) {
                    note_nick(chat);
                    emit_frame(convo_frame(chat));
                }
            } catch (...) {
            }
        };
        callbacks.conversation_removed = [](session::client::ConversationId&& id) {
            try {
                if (id.type() == session::client::ConversationId::Type::dm) {
                    const std::string who = id.to_string();
                    clear_contact_caches(who);
                    emit_frame({{"e", "removed"}, {"from", who}});
                }
            } catch (...) {
            }
        };
        callbacks.conversation_list_replaced = [](std::vector<session::client::AnyConversation>&& chats) {
            try {
                for (const auto& chat : chats) {
                    if (chat.id().type() != session::client::ConversationId::Type::dm) {
                        continue;
                    }
                    note_nick(chat);
                    emit_frame(convo_frame(chat));
                }
            } catch (...) {
            }
        };
        callbacks.request_list_replaced = [](std::vector<session::client::AnyConversation>&& chats) {
            try {
                for (const auto& chat : chats) {
                    if (chat.id().type() != session::client::ConversationId::Type::dm) {
                        continue;
                    }
                    note_nick(chat);
                    emit_frame(convo_frame(chat));
                }
            } catch (...) {
            }
        };
        callbacks.messages_updated = [](std::vector<session::client::Message>&& messages) {
            for (const auto& message : messages) {
                if (message.deleted || message.outgoing) {
                    print_incoming(message, false, {});
                }
                if (!message.deleted && serving && message.id > 0) {
                    emit_frame({
                            {"e", "reactions"},
                            {"chat", message.conversation.to_string()},
                            {"libraryId", message.id},
                            {"reactions", reactions_json(message)},
                    });
                }
            }
        };
        callbacks.request_response = [](std::string who, bool pending) {
            try {
                emit_frame({
                        {"e", "convo"},
                        {"from", who},
                        {"priority", 0},
                        {"request", false},
                        {"acceptancePending", pending},
                        {"ok", true},
                });
            } catch (...) {
            }
        };
        callbacks.typing_indicator = [](session::client::ConversationId&& cid, bool typing, session::sys_ms ts) {
            try {
                if (!serving) {
                    return;
                }
                const std::string from = cid.to_string();
                if (sender_blocked(from) || known_request(from)) {
                    return;
                }
                emit_frame({
                        {"e", "typing"},
                        {"from", from},
                        {"typing", typing},
                        {"sentAt", session::epoch_ms(ts)},
                });
            } catch (...) {
            }
        };
        callbacks.read_receipt = [](session::client::ConversationId&& cid, std::vector<session::sys_ms>&& timestamps) {
            try {
                if (!serving || timestamps.empty()) {
                    return;
                }
                const std::string from = cid.to_string();
                if (sender_blocked(from)) {
                    return;
                }
                nlohmann::json list = nlohmann::json::array();
                for (const auto& ts : timestamps) {
                    list.push_back(session::epoch_ms(ts));
                }
                emit_frame({
                        {"e", "read_receipt"},
                        {"from", from},
                        {"timestamps", std::move(list)},
                });
            } catch (...) {
            }
        };
        callbacks.reaction_received = [](session::client::ReactionEvent&& ev) {
            try {
                if (!apply_reaction_event(ev, false)) {
                    return;
                }
                if (serving && ev.target_message_id && *ev.target_message_id > 0) {
                    const std::string chat = ev.conversation.to_string();
                    emit_frame({
                            {"e", "reactions"},
                            {"chat", chat},
                            {"libraryId", *ev.target_message_id},
                            {"reactions",
                             reactions_json_for_target(
                                     chat,
                                     hex_bytes(ev.target_author),
                                     ev.target_timestamp,
                                     ev.target_msgid)},
                    });
                }
            } catch (...) {
            }
        };
        callbacks.messages_added = [&live_client](std::vector<session::client::Message>&& messages) {
            for (const auto& message : messages) {
                const std::string sender = hex_bytes(message.sender);
                const bool request = known_request(sender);
                if (!request && !message.outgoing) {
                    requests_dirty = true;
                }
                names_dirty = true;
                if (message.outgoing) {
                    print_incoming(message, request, {});
                    continue;
                }
                if (hold_opening(message, request)) {
                    continue;
                }
                present_added(live_client, message, request);
            }
        };
        if (restore_seed) {
            return std::unique_ptr<session::client::Client>(new session::client::Client{
                    db_path,
                    std::move(callbacks),
                    session::sqlite::Encryption::ChaCha20,
                    session::sqlite::raw_key{key},
                    session::core::predefined_seed{std::span<const std::byte, 32>{*restore_seed}},
            });
        }
        return std::unique_ptr<session::client::Client>(new session::client::Client{
                db_path,
                std::move(callbacks),
                session::sqlite::Encryption::ChaCha20,
                session::sqlite::raw_key{key},
        });
    };
    std::unique_ptr<session::client::Client> opened;
    try {
        opened = open_client();
    } catch (const SQLite::Exception& ex) {
        if (!not_a_database(ex) || !restore_seed) {
            if (not_a_database(ex)) {
                fail("key-refused");
            }
            throw;
        }
        replace_unreadable_client_db(db_path);
        opened = open_client();
    } catch (const std::exception& ex) {
        const bool bad_db = std::string(ex.what()).find("not a database") != std::string::npos;
        if (!bad_db || !restore_seed) {
            if (bad_db) {
                fail("key-refused");
            }
            throw;
        }
        replace_unreadable_client_db(db_path);
        opened = open_client();
    }
    live_client = opened.get();
    g_reactions_client = opened.get();
    session::client::Client& client = *opened;
    sodium_memzero(key.data(), key.size());
    if (restore_seed) {
        sodium_memzero(restore_seed->data(), restore_seed->size());
        restore_seed.reset();
    }
    refuse_plaintext_database(db_path);
    const auto session_id = client.core.globals.session_id_hex();
    serving = std::getenv("S05_CLIENT_SERVE") != nullptr;
    if (!serving) {
        std::cout << "backend " << kBackend << "\n";
        std::cout << "session_id " << session_id << "\n";
    }
    if (std::getenv("S05_CLIENT_CHECK")) {
        std::cout << "check ok\n";
        return 0;
    }
    if (std::getenv("S05_CLIENT_PROFILE_CHECK")) {
        apply_saved_display_name(client);
        std::cout << "profile " << client.display_name(session::await) << "\n";
        return 0;
    }
    if (const char* contact_id = std::getenv("S05_CLIENT_CONTACT_CHECK")) {
        auto parsed = session::client::ConversationId::parse(contact_id);
        if (std::getenv("S05_CLIENT_BLOCK")) {
            client.set_blocked(parsed, true, session::await);
        }
        if (std::getenv("S05_CLIENT_UNBLOCK")) {
            client.set_blocked(parsed, false, session::await);
        }
        if (std::getenv("S05_CLIENT_LOCAL_LINE")) {
            client.send_message(parsed, {.body = "local-line"}, session::await);
        }
        if (std::getenv("S05_CLIENT_FORGET")) {
            if (auto dm = client.dm(parsed, session::await)) {
                dm->set_priority(-1, session::await);
            }
        }
        bool blocked = false;
        int count = 0;
        if (auto found = client.conversation(parsed, session::await)) {
            if (auto* dm = found->dm()) {
                blocked = dm->blocked;
            }
            count = static_cast<int>(found->messages(50, session::await).size());
        }
        std::cout << "blocked " << (blocked ? 1 : 0) << "\n";
        std::cout << "messages " << count << "\n";
        return 0;
    }
    if (const char* page_count = std::getenv("S05_CLIENT_PAGE_CHECK")) {
        int count = std::atoi(page_count);
        if (count < 1) {
            count = 1;
        }
        if (count > 500) {
            count = 500;
        }
        auto id = session::client::ConversationId::parse(std::string("05") + std::string(64, 'b'));
        for (int index = 0; index < count; ++index) {
            client.send_message(id, {.body = "page-" + std::to_string(index)}, session::await);
        }
        int got = 0;
        if (auto chat = client.dm(id, session::await)) {
            std::optional<session::client::MessageCursor> before;
            for (int page = 0; page < 50; ++page) {
                auto batch = chat->messages(100, before, session::await);
                got += static_cast<int>(batch.size());
                if (static_cast<int>(batch.size()) < 100) {
                    break;
                }
                before = batch.back().cursor();
            }
        }
        std::cout << "paged " << got << "\n";
        return got == count ? 0 : 1;
    }
    if (serving) {
        return serve_loop(client, db_path);
    }
    fail("serve-mode-required");
    return 1;
}
