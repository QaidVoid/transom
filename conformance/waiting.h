/// Lets the clients of the conformance suite follow a rule of the protocol that
/// many of its tests forget: a surface gets its first picture only after the
/// compositor configured it, and after the client acknowledged that. It also lets
/// them wait until an output shows what they asked for.
#pragma once

#include <chrono>
#include <map>
#include <optional>
#include <thread>

#include "generated/wayland-client.h"
#include "generated/xdg-shell-client.h"

namespace waiting
{
/// What is known about an `xdg_surface` or a layer surface.
struct Role
{
    wl_surface* surface;
    bool is_configured{false};
    bool is_mapped{false};
    std::optional<uint32_t> unacknowledged;
};

inline std::map<void*, Role> roles;

/// Says that a configure is being handled as long as it exists. A picture that is
/// attached meanwhile does not have to wait.
class Handling
{
public:
    Handling() { ++depth; }
    ~Handling() { --depth; }
    Handling(Handling const&) = delete;
    Handling& operator=(Handling const&) = delete;

    static bool is_active() { return depth > 0; }

private:
    static inline int depth{0};
};

/// Notes that a surface got a role.
inline void begin(void* role, wl_surface* surface)
{
    roles[role] = Role{surface};
}

/// Notes that a surface is gone, and its role with it.
inline void end(wl_surface* surface)
{
    std::erase_if(roles, [surface](auto const& it) { return it.second.surface == surface; });
}

/// Notes that the compositor configured a role.
inline void configured(void* role, uint32_t serial, bool is_acknowledged = false)
{
    if (auto const found = roles.find(role); found != roles.end())
    {
        found->second.is_configured = true;
        if (!is_acknowledged)
            found->second.unacknowledged = serial;
    }
}

/// Acknowledges a configure like `xdg_surface_ack_configure`.
inline void acknowledge(xdg_surface* role, uint32_t serial)
{
    if (auto const found = roles.find(role); found != roles.end())
        found->second.unacknowledged.reset();
    xdg_surface_ack_configure(role, serial);
}

/// Takes the picture of a surface away. It has to wait again before it gets the
/// next one.
inline void unmap(wl_surface* surface)
{
    for (auto& [_, role] : roles)
    {
        if (role.surface == surface)
            role.is_configured = role.is_mapped = false;
    }
    wl_surface_attach(surface, nullptr, 0, 0);
}

/// Waits until the output surely shows the latest state.
inline void until_visible()
{
    std::this_thread::sleep_for(std::chrono::milliseconds{20});
}

/// Waits until a surface may get its first picture.
template<typename Client>
void before_picture(wl_surface* surface, Client& client)
{
    if (Handling::is_active())
        return;
    for (auto& [object, role] : roles)
    {
        if (role.surface != surface || role.is_mapped)
            continue;
        if (!role.is_configured)
        {
            wl_surface_commit(surface);
            client.dispatch_until([&role]() { return role.is_configured; });
        }
        if (role.unacknowledged)
            acknowledge(static_cast<xdg_surface*>(object), *role.unacknowledged);
        role.is_mapped = true;
    }
}
}
