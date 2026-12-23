// SPDX-License-Identifier: AGPL-3.0-only
//! How many game connections the server takes. A server that listens to a network must not run
//! out of memory because somebody opens connections without end.

use std::{collections::HashMap, net::IpAddr, sync::Arc};

use parking_lot::Mutex;

/// Connections of all players together.
const MOST: usize = 256;
/// Connections from one address. A household or a VPN can show many players as one. This
/// computer has no limit of its own, because a tunnel shows all its players as local ones.
const MOST_PER_ADDRESS: usize = 32;

#[derive(Clone, Default)]
pub(crate) struct Admission(Arc<Mutex<Open>>);

#[derive(Default)]
struct Open {
    total: usize,
    by_address: HashMap<IpAddr, usize>,
    /// The operator has been told that connections are turned away.
    told: bool,
}

/// A connection that counts until this is dropped.
pub(crate) struct Admitted {
    open: Admission,
    address: IpAddr,
}

impl Admission {
    /// Counts a connection from `address`; `None` when there are too many already.
    pub(crate) fn admit(&self, address: IpAddr) -> Option<Admitted> {
        let address = address.to_canonical();
        let mut open = self.0.lock();
        let here = open.by_address.get(&address).copied().unwrap_or(0);
        if open.total >= MOST || (here >= MOST_PER_ADDRESS && !address.is_loopback()) {
            if !std::mem::replace(&mut open.told, true) {
                tracing::warn!(
                    "Turned a connection from {address} away: {here} from there and {} in all are \
                     open. Further ones are not reported until there is room again.",
                    open.total
                );
            }
            return None;
        }
        open.told = false;
        open.total += 1;
        *open.by_address.entry(address).or_default() += 1;
        Some(Admitted {
            open: self.clone(),
            address,
        })
    }
}

impl Drop for Admitted {
    fn drop(&mut self) {
        let mut open = self.open.0.lock();
        open.total -= 1;
        if let Some(here) = open.by_address.get_mut(&self.address) {
            *here -= 1;
            if *here == 0 {
                open.by_address.remove(&self.address);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn one_address_cannot_take_every_place_and_gives_its_places_back() {
        let admission = Admission::default();
        let stranger = IpAddr::from([192, 0, 2, 1]);
        let mut open: Vec<_> = (0..MOST_PER_ADDRESS)
            .map(|_| admission.admit(stranger).unwrap())
            .collect();
        assert!(admission.admit(stranger).is_none());
        // The same address in its longer form.
        let mapped = Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped();
        assert!(admission.admit(mapped.into()).is_none());
        assert!(admission.admit([192, 0, 2, 2].into()).is_some());
        open.pop();
        assert!(admission.admit(stranger).is_some());
        open.clear();
        assert!(admission.0.lock().by_address.is_empty());
    }

    #[test]
    fn this_computer_has_the_whole_server_but_no_more() {
        let admission = Admission::default();
        let local = IpAddr::from(Ipv4Addr::LOCALHOST);
        let open: Vec<_> = (0..MOST).map(|_| admission.admit(local).unwrap()).collect();
        assert!(admission.admit(local).is_none());
        assert!(admission.admit([192, 0, 2, 1].into()).is_none());
        drop(open);
        assert!(admission.admit(local).is_some());
    }
}
