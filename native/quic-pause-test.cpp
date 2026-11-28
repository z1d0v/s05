#include "send-state.hpp"

#include <arpa/inet.h>
#include <netinet/in.h>
#include <oxen/quic/address.hpp>
#include <oxen/quic/btstream.hpp>
#include <oxen/quic/connection.hpp>
#include <oxen/quic/endpoint.hpp>
#include <oxen/quic/gnutls_crypto.hpp>
#include <oxen/quic/loop.hpp>
#include <oxen/quic/opt.hpp>
#include <signal.h>
#include <sodium.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>

#include <atomic>
#include <cerrno>
#include <chrono>
#include <cstdlib>
#include <future>
#include <iostream>
#include <string>
#include <thread>
#include <utility>

using namespace std::chrono_literals;
using session::core::MessageSendStatus;
using namespace sc_native;

namespace {

pid_t g_active_child = -1;

pid_t waitpid_eintr(pid_t pid, int* status, int options) {
    pid_t rv;
    do {
        rv = ::waitpid(pid, status, options);
    } while (rv < 0 && errno == EINTR);
    return rv;
}

void cleanup_active_child() {
    if (g_active_child > 0) {
        const pid_t pid = g_active_child;
        g_active_child = -1;
        (void)::kill(pid, SIGKILL);
        int st = 0;
        (void)waitpid_eintr(pid, &st, 0);
    }
}

struct ChildGuard {
    explicit ChildGuard(pid_t pid) { g_active_child = pid; }
    ~ChildGuard() { cleanup_active_child(); }
    void release() { g_active_child = -1; }
};

void check(bool cond, const char* msg) {
    if (!cond) {
        cleanup_active_child();
        std::cerr << "FAIL: " << msg << "\n";
        std::exit(1);
    }
}

bool read_all(int fd, void* buf, size_t len) {
    auto* p = static_cast<char*>(buf);
    size_t got = 0;
    while (got < len) {
        ssize_t n = ::read(fd, p + got, len - got);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return false;
        }
        if (n == 0)
            return false;
        got += static_cast<size_t>(n);
    }
    return true;
}

bool write_all(int fd, const void* buf, size_t len) {
    const auto* p = static_cast<const char*>(buf);
    size_t sent = 0;
    while (sent < len) {
        ssize_t n = ::write(fd, p + sent, len - sent);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return false;
        }
        if (n == 0)
            return false;
        sent += static_cast<size_t>(n);
    }
    return true;
}

struct EdKeypair {
    std::string seed;
    std::string pubkey;
};

EdKeypair make_ed_keypair(uint8_t fill) {
    unsigned char seed[crypto_sign_SEEDBYTES];
    unsigned char pk[crypto_sign_PUBLICKEYBYTES];
    unsigned char sk[crypto_sign_SECRETKEYBYTES];
    for (size_t i = 0; i < sizeof(seed); ++i)
        seed[i] = static_cast<unsigned char>(fill + i);
    check(crypto_sign_seed_keypair(pk, sk, seed) == 0, "ed25519 keygen");
    return {
        std::string(reinterpret_cast<const char*>(seed), sizeof(seed)),
        std::string(reinterpret_cast<const char*>(pk), sizeof(pk)),
    };
}

struct QuicReplyResult {
    bool timed_out = false;
    std::string body;
};

// Runs a real loopback oxen-libquic BTRequestStream command where the client
// runs in a forked child process frozen with OS SIGSTOP/SIGCONT (interrupting
// epoll_wait with EINTR) while the peer's genuine response sits in the child's
// kernel UDP receive queue past request and/or idle expiry.
QuicReplyResult run_paused_loopback_request(
        std::chrono::milliseconds client_idle_timeout,
        std::chrono::milliseconds req_timeout,
        std::chrono::milliseconds client_pause,
        const std::string& response_body,
        int prepend_udp_packets,
        bool server_sends_reply) {
    using namespace oxen::quic;

    auto server_keys = make_ed_keypair(0x21);
    auto client_keys = make_ed_keypair(0x61);

    int to_child[2]{-1, -1};
    int to_parent[2]{-1, -1};
    check(::pipe(to_child) == 0 && ::pipe(to_parent) == 0, "pipe");

    std::cout.flush();
    std::cerr.flush();
    pid_t pid = ::fork();
    check(pid >= 0, "fork");

    if (pid == 0) {
        ::close(to_child[1]);
        ::close(to_parent[0]);
        uint16_t server_port = 0;
        if (!read_all(to_child[0], &server_port, sizeof(server_port)))
            ::_exit(2);
        ::close(to_child[0]);

        Loop client_loop;
        auto client_tls = GNUTLSCreds::make_from_ed_keys(client_keys.seed, client_keys.pubkey);
        auto client_ep = Endpoint::endpoint(client_loop, Address{"127.0.0.1", 0});
        const uint16_t client_port = client_ep->local().port();
        if (!write_all(to_parent[1], &client_port, sizeof(client_port)))
            ::_exit(3);

        RemoteAddress server_addr{server_keys.pubkey, "127.0.0.1", server_port};
        auto conn = client_ep->connect(server_addr, client_tls, opt::idle_timeout{client_idle_timeout});
        auto stream = conn->open_stream<BTRequestStream>();

        std::promise<bool> ping_ok;
        auto ping_fut = ping_ok.get_future();
        stream->command("ping", "hi", 3s, [&](message m) {
            ping_ok.set_value(!m.timed_out && m.body() == "pong");
        });
        if (ping_fut.wait_for(5s) != std::future_status::ready || !ping_fut.get())
            ::_exit(4);

        std::promise<QuicReplyResult> result_prom;
        auto result_fut = result_prom.get_future();
        stream->command("store", "6mb-envelope", req_timeout, [&](message m) {
            result_prom.set_value(QuicReplyResult{m.timed_out, std::string{m.body()}});
        });

        if (result_fut.wait_for(5s) != std::future_status::ready)
            ::_exit(5);
        auto res = result_fut.get();
        uint8_t timed_out = res.timed_out ? 1 : 0;
        uint32_t body_len = static_cast<uint32_t>(res.body.size());
        if (!write_all(to_parent[1], &timed_out, sizeof(timed_out)) ||
            !write_all(to_parent[1], &body_len, sizeof(body_len)) ||
            (body_len > 0 && !write_all(to_parent[1], res.body.data(), body_len)))
            ::_exit(6);
        ::close(to_parent[1]);
        conn.reset();
        stream.reset();
        client_ep.reset();
        ::_exit(0);
    }

    ChildGuard child_guard(pid);
    ::close(to_child[0]);
    ::close(to_parent[1]);

    Loop server_loop;
    auto server_tls = GNUTLSCreds::make_from_ed_keys(server_keys.seed, server_keys.pubkey);
    std::atomic<uint16_t> client_port{0};
    std::promise<void> store_received;
    auto store_received_fut = store_received.get_future();
    std::optional<message> held_msg;

    stream_constructor_callback server_ctor = [&](Connection& c, Endpoint& e, std::optional<int64_t>) {
        auto s = e.loop.make_shared<BTRequestStream>(c, e);
        s->register_handler("ping", [](message msg) { msg.respond("pong"); });
        s->register_handler("store", [&](message msg) {
            if (server_sends_reply)
                held_msg.emplace(std::move(msg));
            store_received.set_value();
        });
        return s;
    };

    auto server_ep = Endpoint::endpoint(server_loop, Address{"127.0.0.1", 0});
    server_ep->listen(server_tls, server_ctor, opt::idle_timeout{5s});
    const uint16_t server_port = server_ep->local().port();
    check(write_all(to_child[1], &server_port, sizeof(server_port)), "write server_port");
    ::close(to_child[1]);

    uint16_t cport = 0;
    check(read_all(to_parent[0], &cport, sizeof(cport)), "read client_port");
    client_port.store(cport);

    check(store_received_fut.wait_for(5s) == std::future_status::ready, "server received store");

    if (server_sends_reply) {
        if (client_pause > 0ms) {
            std::this_thread::sleep_for(25ms);
            check(::kill(pid, SIGSTOP) == 0, "SIGSTOP child");
            int st = 0;
            check(waitpid_eintr(pid, &st, WUNTRACED) == pid && WIFSTOPPED(st), "child stopped");
        }

        if (prepend_udp_packets > 0) {
            int fd = ::socket(AF_INET, SOCK_DGRAM, 0);
            check(fd >= 0, "udp flood socket");
            sockaddr_in dst{};
            dst.sin_family = AF_INET;
            dst.sin_port = htons(client_port.load());
            dst.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
            char noise[32]{};
            for (int i = 0; i < prepend_udp_packets; ++i) {
                ssize_t n;
                do {
                    n = ::sendto(fd, noise, sizeof(noise), 0, reinterpret_cast<sockaddr*>(&dst), sizeof(dst));
                } while (n < 0 && errno == EINTR);
            }
            ::close(fd);
        }

        server_loop.call_get([&] {
            if (held_msg) {
                held_msg->respond(response_body);
                held_msg.reset();
            }
        });

        if (client_pause > 0ms) {
            std::this_thread::sleep_for(client_pause);
            check(::kill(pid, SIGCONT) == 0, "SIGCONT child");
        }
    }

    uint8_t timed_out = 1;
    uint32_t body_len = 0;
    check(read_all(to_parent[0], &timed_out, sizeof(timed_out)), "read timed_out");
    check(read_all(to_parent[0], &body_len, sizeof(body_len)), "read body_len");
    std::string body(body_len, '\0');
    if (body_len > 0)
        check(read_all(to_parent[0], body.data(), body_len), "read body");
    ::close(to_parent[0]);

    int st = 0;
    const pid_t reaped = waitpid_eintr(pid, &st, 0);
    if (reaped == pid)
        child_guard.release();
    check(reaped == pid && WIFEXITED(st) && WEXITSTATUS(st) == 0, "child exited 0");
    server_ep.reset();
    return QuicReplyResult{timed_out != 0, std::move(body)};
}

void test_quic_buffered_reply_after_pause() {
    check(sodium_init() >= 0, "sodium_init");

    // 1. Pause exceeds BOTH BTRequestStream req_timeout (350ms) AND QUIC
    //    idle_timeout (500ms), reproducing the 50s SIGSTOP/SIGCONT race where
    //    Connection::packet_retransmit_timer hit ERR_IDLE_CLOSE before EV_READ.
    {
        const std::string reply = R"({"hash":"swarm-proof-idle"})";
        auto r = run_paused_loopback_request(500ms, 350ms, 650ms, reply, 0, true);
        check(!r.timed_out, "buffered reply past idle_timeout must not time out");
        check(r.body == reply, "buffered reply past idle_timeout must preserve genuine body");
        auto parsed = nlohmann::json::parse(r.body);
        auto hash = parsed.value("hash", std::string{});
        check(classify_store_response(true, r.timed_out, 200, hash) == MessageSendStatus::success,
              "genuine buffered 200+hash must classify as success");
        std::cout << "ok quic_buffered_reply_after_idle_pause\n";
    }

    // 2. Pause exceeds BTRequestStream req_timeout (350ms) while staying below
    //    QUIC idle_timeout (5s), exercising BTRequestStream::timeout drain.
    {
        const std::string reply = R"({"hash":"swarm-proof-bt"})";
        auto r = run_paused_loopback_request(5000ms, 350ms, 550ms, reply, 0, true);
        check(!r.timed_out, "buffered reply past bt req_timeout must not time out");
        check(r.body == reply, "buffered reply past bt req_timeout must preserve genuine body");
        std::cout << "ok quic_buffered_reply_after_bt_timeout_pause\n";
    }

    // 3. Genuine reply sits behind 80 queued UDP datagrams (past the normal
    //    64-packet MAX_RECEIVE_PER_LOOP cap) while the loop is paused past expiry.
    {
        const std::string reply = R"({"hash":"swarm-proof-burst"})";
        auto r = run_paused_loopback_request(500ms, 350ms, 650ms, reply, 80, true);
        check(!r.timed_out, "buffered reply past 64-packet batch must not time out");
        check(r.body == reply, "buffered reply past 64-packet batch must preserve genuine body");
        std::cout << "ok quic_buffered_reply_past_64_packet_batch\n";
    }

    // 4. Guardrail: when the peer genuinely does NOT reply, the request MUST
    //    still time out and classify as network_error (never faking sent).
    {
        auto r = run_paused_loopback_request(5000ms, 350ms, 0ms, "", 0, false);
        check(r.timed_out, "silent peer must still time out");
        check(r.body.empty(), "silent peer must have empty body");
        check(classify_store_response(false, r.timed_out, 0, std::nullopt) == MessageSendStatus::network_error,
              "genuine timeout must remain network_error");
        std::cout << "ok quic_real_timeout_never_fakes_sent\n";
    }
}

}  // namespace

int main() {
    test_quic_buffered_reply_after_pause();
    return 0;
}
