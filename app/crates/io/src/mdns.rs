//! Announces OSC Query on the local network (mDNS / Bonjour / Zeroconf):
//! `_oscjson._tcp` points at the webserver, `_osc._udp` at the OSC input,
//! so controllers list this app without typing an address. Dropping the
//! [`Announce`] takes both off the network. [`Browse`] lists the other apps
//! that announce theirs.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::{IoError, Result};

const OSC_QUERY: &str = "_oscjson._tcp.local.";

pub struct Announce {
    daemon: ServiceDaemon,
    names: Vec<String>,
}

impl Announce {
    /// Start announcing `name` with its OSC Query (HTTP) and OSC ports.
    pub fn start(name: &str, http_port: u16, osc_port: Option<u16>) -> Result<Self> {
        let err = |e: mdns_sd::Error| IoError::Other(format!("mDNS: {e}"));
        let daemon = ServiceDaemon::new().map_err(err)?;
        // A host name of our own (the computer's own name isn't known portably);
        // the port keeps two instances on one computer apart.
        let host = format!("lavmfx-{http_port}.local.");
        let mut services = vec![(OSC_QUERY, http_port)];
        if let Some(p) = osc_port {
            services.push(("_osc._udp.local.", p));
        }
        let mut names = Vec::new();
        for (ty, port) in services {
            let info = ServiceInfo::new(ty, name, &host, "", port, &[("txtvers", "1")][..])
                .map_err(err)?
                .enable_addr_auto();
            names.push(info.get_fullname().to_owned());
            daemon.register(info).map_err(err)?;
        }
        Ok(Self { daemon, names })
    }

    /// `full_name` (of a [`Found`]) is this very announcement.
    pub fn is_own(&self, full_name: &str) -> bool {
        self.names.iter().any(|n| n.eq_ignore_ascii_case(full_name))
    }
}

impl Drop for Announce {
    fn drop(&mut self) {
        for n in &self.names {
            let _ = self.daemon.unregister(n);
        }
        let _ = self.daemon.shutdown();
    }
}

/// An OSC Query server on the local network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub ip: Ipv4Addr,
    pub port: u16,
}

/// Looks for OSC Query servers until dropped.
pub struct Browse {
    daemon: ServiceDaemon,
    rx: Receiver<ServiceEvent>,
    lan: Option<Ipv4Addr>,
    /// By full service name.
    found: BTreeMap<String, Found>,
}

impl Browse {
    pub fn start() -> Result<Self> {
        let err = |e: mdns_sd::Error| IoError::Other(format!("mDNS: {e}"));
        let daemon = ServiceDaemon::new().map_err(err)?;
        let rx = daemon.browse(OSC_QUERY).map_err(err)?;
        let lan = match lan_address() {
            Some(IpAddr::V4(a)) => Some(a),
            _ => None,
        };
        Ok(Self {
            daemon,
            rx,
            lan,
            found: BTreeMap::new(),
        })
    }

    /// What's on the network now, by full service name.
    pub fn poll(&mut self) -> &BTreeMap<String, Found> {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                ServiceEvent::ServiceResolved(s) => {
                    let ips = s.addresses.iter().filter_map(|a| match a.to_ip_addr() {
                        IpAddr::V4(a) => Some(a),
                        IpAddr::V6(_) => None,
                    });
                    if let Some(ip) = nearest(ips, self.lan) {
                        let name = s.fullname.trim_end_matches(OSC_QUERY).trim_end_matches('.');
                        let name = mdns_sd::instance_name_unescaped(name).to_string();
                        let port = s.port;
                        self.found.insert(s.fullname.clone(), Found { name, ip, port });
                    }
                }
                ServiceEvent::ServiceRemoved(_, full) => {
                    self.found.remove(&full);
                }
                _ => {}
            }
        }
        &self.found
    }
}

impl Drop for Browse {
    fn drop(&mut self) {
        let _ = self.daemon.stop_browse(OSC_QUERY);
        let _ = self.daemon.shutdown();
    }
}

/// The address to use of a computer that has several (virtual networks,
/// containers): one on this computer's own network first, loopback last.
fn nearest(ips: impl Iterator<Item = Ipv4Addr>, lan: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    let near = |a: &Ipv4Addr| lan.is_some_and(|l| l.octets()[..3] == a.octets()[..3]);
    ips.min_by_key(|a| (a.is_loopback(), !near(a), *a))
}

/// This computer's address on the local network. Connecting a UDP socket
/// only picks the route; nothing is sent.
pub fn lan_address() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("10.255.255.255:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Announces on the real network: run by hand with `--ignored`.
    #[test]
    #[ignore = "uses the local network"]
    fn finds_an_announced_app() {
        let a = Announce::start("LAVMFX mDNS test.1", 47_391, None).unwrap();
        let mut b = Browse::start().unwrap();
        let look = |b: &mut Browse| b.poll().iter().find(|(n, _)| a.is_own(n)).map(|(_, f)| f.clone());
        for _ in 0..80 {
            if let Some(f) = look(&mut b) {
                assert_eq!((f.name.as_str(), f.port), ("LAVMFX mDNS test.1", 47_391));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("not found");
    }

    #[test]
    fn the_nearest_address() {
        let ips = || {
            ["127.0.0.1", "172.17.0.1", "192.168.1.9"]
                .map(|a| a.parse().unwrap())
                .into_iter()
        };
        let lan = Some(Ipv4Addr::new(192, 168, 1, 4));
        assert_eq!(nearest(ips(), lan), Some(Ipv4Addr::new(192, 168, 1, 9)));
        assert_eq!(nearest(ips(), None), Some(Ipv4Addr::new(172, 17, 0, 1)));
        assert_eq!(nearest(ips().take(1), lan), Some(Ipv4Addr::LOCALHOST));
        assert_eq!(nearest(ips().take(0), lan), None);
    }
}
