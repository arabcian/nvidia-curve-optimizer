#pragma once
// GUI-process registry. Tracks actual helper lifetime, not widget polling.
// This is not a cross-process hardware lock: root helpers keep their own locks.
#include "operationclaims.h"
#include <cstdint>
#include <chrono>
#include <map>
#include <optional>
#include <string>
#include <utility>

namespace operations {
enum class Phase { Running, TimedOut, OwnerGone };
struct Entry { std::uint64_t id; std::string resource; Phase phase; std::chrono::system_clock::time_point time; std::vector<Claim> claims; };
class Registry {
    std::uint64_t next_ = 0;
    std::map<std::uint64_t, Entry> active_;
public:
    // Called on the GUI thread. All claims are checked before any is acquired;
    // the entry owns them until finish(), including after timeout or owner loss.
    std::optional<std::uint64_t> tryBegin(std::string resource, RequestClaims request) {
        const auto id = ++next_;
        Entry e{id, std::move(resource), Phase::Running, std::chrono::system_clock::now(), std::move(request.claims)};
        if (!request.recoveryOverride) for (const auto &item : active_) for (const auto &a : item.second.claims)
            for (const auto &b : e.claims) if (conflicts(a,b)) return std::nullopt;
        active_.emplace(id, std::move(e)); return id;
    }
    std::uint64_t begin(std::string resource) { return *tryBegin(std::move(resource),{}); }
    bool transition(std::uint64_t id, Phase phase) {
        auto it = active_.find(id);
        if (it == active_.end() || phase == Phase::Running || it->second.phase == phase) return false;
        // A timeout is more important than the later disappearance of a widget.
        if (it->second.phase == Phase::TimedOut) return false;
        it->second.phase = phase; it->second.time = std::chrono::system_clock::now(); return true;
    }
    bool finish(std::uint64_t id) { return active_.erase(id) != 0; }
    const auto &active() const { return active_; }
};
}
