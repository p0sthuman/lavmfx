//! Announces OSC Query on the local network (mDNS / Bonjour / Zeroconf):
//! `_oscjson._tcp` points at the webserver, `_osc._udp` at the OSC input,
//! so controllers list this app without typing an address. Dropping the
//! [`Announce`] takes both off the network.

use mdns_sd::{ServiceDaemon, ServiceInfo};

use crate::{IoError, Result};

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
        let mut services = vec![("_oscjson._tcp.local.", http_port)];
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
}

impl Drop for Announce {
    fn drop(&mut self) {
        for n in &self.names {
            let _ = self.daemon.unregister(n);
        }
        let _ = self.daemon.shutdown();
    }
}
