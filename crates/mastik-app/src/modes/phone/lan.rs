//! Which network a share listens on: the private ranges a client may come from,
//! and this computer's LAN address, read from the routes and the adapter list.

use super::*;

/// Whether `ip` may follow a share: a private, link-local or loopback address,
/// never a public one.
pub(crate) fn allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback(),
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return allowed(IpAddr::V4(v4));
            }
            let first = v.segments()[0];
            v.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// This computer's address on its private network, as a phone on the same Wi-Fi
/// reaches it. A VPN's tunnel often holds a private address and carries the
/// routes too, so an address a Wi-Fi or Ethernet adapter holds wins over what the
/// routes say. `None` off a network or on a public address only.
pub(super) fn local_ip() -> Option<IpAddr> {
    let routed: Vec<Ipv4Addr> = ["10.255.255.255:9", "192.168.255.255:9", "172.31.255.255:9"]
        .into_iter()
        .filter_map(routed_from)
        .collect();
    choose_ip(&routed, &adapters()).map(IpAddr::V4)
}

/// What the adapter list says: the private addresses LAN adapters hold, and
/// those tunnels hold. Both empty when the list could not be read.
#[derive(Default)]
pub(super) struct Adapters {
    pub lan: Vec<Ipv4Addr>,
    pub tunnels: Vec<Ipv4Addr>,
}

/// The private address the route to `to` leaves from, read without sending
/// anything.
pub(super) fn routed_from(to: &str) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(to).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(v) if v.is_private() => Some(v),
        _ => None,
    }
}

/// The address to share on: the first `routed` address a LAN adapter holds, else
/// a LAN adapter's first, else the first `routed` one no tunnel holds (a list
/// that could not be read, or a LAN adapter told apart as a VM's switch).
pub(super) fn choose_ip(routed: &[Ipv4Addr], adapters: &Adapters) -> Option<Ipv4Addr> {
    let lan = &adapters.lan;
    routed
        .iter()
        .find(|a| lan.contains(a))
        .or_else(|| lan.first())
        .or_else(|| routed.iter().find(|a| !adapters.tunnels.contains(a)))
        .copied()
}

/// The private IPv4 addresses on Wi-Fi and Ethernet adapters that are up and
/// have a gateway, leaving out the virtual adapters of VPNs and VMs; and those on
/// tunnels, by type or name.
#[cfg(windows)]
fn adapters() -> Adapters {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
        IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    // `u64`s, so the list's structs are aligned.
    let mut buf: Vec<u64> = Vec::new();
    let mut read = false;
    for _ in 0..3 {
        buf = vec![0; (size as usize).div_ceil(8)];
        // SAFETY: the buffer is live and holds at least `size` bytes.
        let r = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET),
                flags,
                std::ptr::null(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match r {
            NO_ERROR => {
                read = true;
                break;
            }
            ERROR_BUFFER_OVERFLOW => continue,
            _ => break,
        }
    }
    let mut out = Adapters::default();
    if !read {
        return out;
    }
    let mut at = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !at.is_null() {
        // SAFETY: `at` is the list's head or a `Next` within `buf`, which lives.
        let a = unsafe { &*at };
        // SAFETY: the description is a NUL-ended wide string in `buf`, or null.
        let description = unsafe { wide(a.Description) };
        let up = a.OperStatus == IfOperStatusUp;
        let into = if up
            && (matches!(
                a.IfType,
                IF_TYPE_PPP | IF_TYPE_TUNNEL | IF_TYPE_PROP_VIRTUAL
            ) || tunnel_adapter(&description))
        {
            Some(&mut out.tunnels)
        } else if up
            && matches!(a.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
            && !a.FirstGatewayAddress.is_null()
            && !virtual_adapter(&description)
        {
            Some(&mut out.lan)
        } else {
            None
        };
        if let Some(into) = into {
            let mut u = a.FirstUnicastAddress;
            while !u.is_null() {
                // SAFETY: `u` is the adapter's first address or a `Next` in `buf`.
                let ua = unsafe { &*u };
                let sa = ua.Address.lpSockaddr;
                // SAFETY: a non-null `lpSockaddr` points at a sockaddr in `buf`,
                // a `SOCKADDR_IN` when its family is `AF_INET`.
                if !sa.is_null() && unsafe { (*sa).sa_family } == AF_INET {
                    // SAFETY: as above.
                    let sin = unsafe { &*sa.cast::<SOCKADDR_IN>() };
                    // SAFETY: every field of the address union is plain bytes.
                    let ip = Ipv4Addr::from(unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes());
                    if ip.is_private() {
                        into.push(ip);
                    }
                }
                u = ua.Next;
            }
        }
        at = a.Next;
    }
    out
}

/// A NUL-ended wide string as text; empty for null.
///
/// # Safety
/// `p` is null or points at a NUL-ended UTF-16 string.
#[cfg(windows)]
unsafe fn wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: the caller promises a NUL within the string.
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    // SAFETY: the `n` units before the NUL were just read.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

/// Whether a Windows adapter's description names a VPN's or a VM's virtual
/// adapter, which can wear the Ethernet type (OpenVPN's TAP, Hyper-V's switch).
#[cfg(any(windows, test))]
pub(super) fn virtual_adapter(description: &str) -> bool {
    let d = description.to_lowercase();
    tunnel_adapter(description)
        || ["virtual", "hyper-v", "vmware", "virtualbox"]
            .iter()
            .any(|w| d.contains(w))
}

/// Whether a Windows adapter's description names a VPN's tunnel: by its words,
/// or as a virtual adapter that is no VM's switch, since Cisco AnyConnect's and
/// GlobalProtect's wear the Ethernet type and name no VPN. A VM's switch is not
/// one: a host's LAN address can sit on Hyper-V's.
#[cfg(any(windows, test))]
pub(super) fn tunnel_adapter(description: &str) -> bool {
    let d = description.to_lowercase();
    let vm_switch = ["hyper-v", "vmware", "virtualbox"]
        .iter()
        .any(|w| d.contains(w));
    ["vpn", "tap-", "tunnel", "wireguard"]
        .iter()
        .any(|w| d.contains(w))
        || (d.contains("virtual") && !vm_switch)
}

/// The private IPv4 addresses on interfaces that are up and neither loopback nor
/// point-to-point, leaving out tunnels and the bridges of VPNs, VMs and containers
/// by name; and those on tunnels, point-to-point or by name.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn adapters() -> Adapters {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: the pointer is a live local, filled by the call.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Adapters::default();
    }
    let has = |flags: libc::c_uint, f: libc::c_int| flags & f as libc::c_uint != 0;
    let mut out = Adapters::default();
    let mut at = head;
    while !at.is_null() {
        // SAFETY: `at` is the list's head or an `ifa_next`, freed only below.
        let ifa = unsafe { &*at };
        let up = has(ifa.ifa_flags, libc::IFF_UP) && has(ifa.ifa_flags, libc::IFF_RUNNING);
        let loopback = has(ifa.ifa_flags, libc::IFF_LOOPBACK);
        // SAFETY: a non-null `ifa_addr` points at a sockaddr in the list.
        let v4 = !ifa.ifa_addr.is_null()
            && i32::from(unsafe { (*ifa.ifa_addr).sa_family }) == libc::AF_INET;
        if up && !loopback && v4 {
            // SAFETY: `ifa_name` is a NUL-ended name in the list.
            let name = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }.to_string_lossy();
            let into = if has(ifa.ifa_flags, libc::IFF_POINTOPOINT) || tunnel_interface(&name) {
                Some(&mut out.tunnels)
            } else if !virtual_interface(&name) {
                Some(&mut out.lan)
            } else {
                None
            };
            // SAFETY: an `AF_INET` sockaddr is a `sockaddr_in`.
            let sin = unsafe { &*ifa.ifa_addr.cast::<libc::sockaddr_in>() };
            let ip = Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes());
            if let Some(into) = into
                && ip.is_private()
            {
                into.push(ip);
            }
        }
        at = ifa.ifa_next;
    }
    // SAFETY: `head` came from `getifaddrs` and is freed once.
    unsafe { libc::freeifaddrs(head) };
    out
}

/// Whether a Unix interface name is a tunnel's or a VPN's, VM's or container's
/// bridge.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(super) fn virtual_interface(name: &str) -> bool {
    tunnel_interface(name)
        || [
            "docker", "br-", "veth", "virbr", "vmnet", "vboxnet", "bridge", "awdl", "llw", "lxc",
            "lxd", "podman", "cni",
        ]
        .iter()
        .any(|p| name.starts_with(p))
}

/// Whether a Unix interface name is a VPN's tunnel.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(super) fn tunnel_interface(name: &str) -> bool {
    [
        "utun",
        "tun",
        "tap",
        "wg",
        "ppp",
        "ipsec",
        "zt",
        "tailscale",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

/// No adapter list on other platforms; the routes alone choose.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn adapters() -> Adapters {
    Adapters::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A VPN's virtual adapter that names no VPN is a tunnel, so the share
    /// address never falls back to it; a VM's switch is not.
    /// flip: `tunnel_adapter` without its virtual-but-no-switch term → fails at
    /// "AnyConnect".
    #[test]
    fn a_virtual_adapter_that_is_no_vm_switch_is_a_tunnel() {
        let anyconnect =
            "Cisco AnyConnect Secure Mobility Client Virtual Miniport Adapter for Windows x64";
        assert!(tunnel_adapter(anyconnect), "AnyConnect");
        assert!(
            tunnel_adapter("PANGP Virtual Ethernet Adapter"),
            "GlobalProtect"
        );
        assert!(
            !tunnel_adapter("Hyper-V Virtual Ethernet Adapter"),
            "control: a switch"
        );
        assert!(!tunnel_adapter(
            "VMware Virtual Ethernet Adapter for VMnet8"
        ));
        let (vpn, lan) = (Ipv4Addr::new(10, 1, 2, 3), Ipv4Addr::new(192, 168, 1, 5));
        let adapters = Adapters {
            lan: Vec::new(),
            tunnels: vec![vpn],
        };
        assert_eq!(choose_ip(&[vpn, lan], &adapters), Some(lan));
    }
}
