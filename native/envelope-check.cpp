// Sends one DM to an account with no published keys and reports the envelope.
// A v2 nopfs payload starts with 0x00. A v1 envelope does not.
#include <session/client.hpp>
#include <session/clock.hpp>
#include <session/logging.hpp>
#include <session/network/network_config.hpp>
#include <session/network/network_opt.hpp>
#include <session/session_encrypt.hpp>
#include <session/session_protocol.hpp>
#include <session/sqlite.hpp>

#include <sodium.h>

#include <array>
#include <cstdint>
#include <cstdlib>
#include <filesystem>
#include <iostream>
#include <string>
#include <unistd.h>
#include <vector>

namespace fs = std::filesystem;

int main() {
    if (sodium_init() < 0) {
        std::cerr << "sodium\n";
        return 1;
    }
    char tmpl[] = "/tmp/session-envelope-XXXXXX";
    char* made = mkdtemp(tmpl);
    if (!made) {
        std::cerr << "tmpdir\n";
        return 1;
    }
    const fs::path root{made};
    const fs::path db = root / "db.sqlite";
    std::array<std::byte, 32> key{};
    randombytes_buf(key.data(), key.size());
    std::array<std::byte, 32> seed{};
    randombytes_buf(seed.data(), seed.size());

    std::string logs;
    session::logger_reset_level(session::LogLevel::debug);
    session::add_logger([&](std::string_view msg) {
        logs.append(msg);
        logs.push_back('\n');
    });

    session::client::Client client{
            db,
            session::client::callbacks{},
            session::sqlite::Encryption::ChaCha20,
            session::sqlite::raw_key{key},
            session::core::predefined_seed{std::span<const std::byte, 32>{seed}},
    };
    const fs::path cache = root / "net";
    fs::create_directories(cache);
    namespace opt = session::network::opt;
    client.core.make_network(session::network::config::Config{
            opt::netid::mainnet(),
            opt::router::onion_requests(),
            opt::cache_directory{cache},
    });

    std::string recipient(66, 'a');
    recipient[0] = '0';
    recipient[1] = '5';
    if (recipient == client.core.globals.session_id_hex()) {
        recipient[2] = 'b';
    }
    const auto id = session::client::ConversationId::parse(recipient);
    client.send_message(id, session::client::OutgoingMessage{.body = "hello"}, session::await);

    auto access = client.core.globals.account_seed();
    auto secret = access.ed25519_secret();
    std::array<std::byte, 33> raw{};
    for (size_t i = 0; i < recipient.size(); i += 2) {
        const auto byte = static_cast<unsigned>(std::stoul(recipient.substr(i, 2), nullptr, 16));
        raw[i / 2] = static_cast<std::byte>(byte);
    }
    const std::vector<std::byte> plain{std::byte{'h'}, std::byte{'i'}};
    const auto v1 = session::encode_dm_v1(plain, secret, session::clock_now_ms(), raw);
    const auto v2 = session::encrypt_for_recipient_v2_nopfs(secret, raw, plain);
    const bool saw_v1 = logs.find("as v1") != std::string::npos;
    const bool saw_nopfs = logs.find("v2 nopfs") != std::string::npos;
    std::cout << "v1_first " << static_cast<unsigned>(v1.empty() ? 0xff : static_cast<unsigned char>(v1[0])) << "\n";
    std::cout << "v2_first " << static_cast<unsigned>(v2.empty() ? 0xff : static_cast<unsigned char>(v2[0])) << "\n";
    std::cout << "stored_v1 " << (saw_v1 ? "yes" : "no") << "\n";
    std::cout << "stored_nopfs " << (saw_nopfs ? "yes" : "no") << "\n";
    fs::remove_all(root);
    return saw_v1 && !saw_nopfs && !v1.empty() && !v2.empty() ? 0 : 1;
}
