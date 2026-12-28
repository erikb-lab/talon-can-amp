//! The CAN adapter without SocketCAN, for phones: the gs_usb protocol, as in Linux's gs_usb.c.
use crate::can::*;
use nusb::transfer::{Buffer, Bulk, ControlIn, ControlOut, ControlType, In, Out, Recipient, TransferError};
use nusb::{Endpoint, Interface, MaybeFuture};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Vendor and product: canable and other gs_usb adapters, candleLight.
#[cfg(test)]
pub const KNOWN: [(u16, u16); 2] = [(0x1D50, 0x606F), (0x1209, 0x2323)];

const HOST_FORMAT: u8 = 0;
const BITTIMING: u8 = 1;
const MODE: u8 = 2;
const BT_CONST: u8 = 4;
const FRAME: usize = 20;
const RECEIVED: u32 = 0xFFFF_FFFF; // echo id of frames that come from the bus
/// Frames handed over but not yet on the bus. The adapter has room for about 64, received ones included.
const IN_FLIGHT: usize = 20;
const LISTENING: usize = 16;

pub struct UsbCan {
    interface: Interface,
    from: Endpoint<Bulk, In>,
    to: Endpoint<Bulk, Out>,
    waiting: usize, // sent, no echo yet
    got: VecDeque<(u32, [u8; 8])>,
}

fn gone<T>(what: &str, e: impl std::fmt::Display) -> Res<T> {
    Err(Fail::Bus(format!("CAN adapter, {what}: {e}")))
}

/// prop, phase 1, phase 2, jump, prescaler: 1 Mbit/s, sampled as close to 75 % as the clock allows.
fn timing(clock: u32, most1: u32, most2: u32) -> Option<[u32; 5]> {
    let mut best = None;
    for brp in 1..=64 {
        if clock % (1_000_000 * brp) != 0 {
            continue;
        }
        let quanta = clock / (1_000_000 * brp);
        for seg2 in 1..=most2.min(quanta.saturating_sub(3)) {
            let seg1 = quanta - 1 - seg2;
            let off = ((1 + seg1) as f64 / quanta as f64 - 0.75).abs();
            // More quanta place the sample point and the resynchronisation finer.
            if (8..=25).contains(&quanta) && seg1 <= most1 && best.as_ref().is_none_or(|(o, _)| off < *o - 1e-9) {
                best = Some((off, [seg1 / 2, seg1 - seg1 / 2, seg2, (seg2 / 2).clamp(1, 4), brp]));
            }
        }
    }
    best.map(|b| b.1)
}

impl UsbCan {
    pub fn new(interface: Interface) -> Res<UsbCan> {
        let index = interface.interface_number() as u16;
        let set = |request: u8, value: u16, words: &[u32]| {
            let data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let c = ControlOut { control_type: ControlType::Vendor, recipient: Recipient::Interface, request, value, index, data: &data };
            interface.control_out(c, Duration::from_millis(500)).wait().or_else(|e| gone("setup", e))
        };
        set(HOST_FORMAT, 1, &[0x0000_BEEF])?;
        set(MODE, 0, &[0, 0])?; // off: forgets what an earlier run left in it
        let c = ControlIn { control_type: ControlType::Vendor, recipient: Recipient::Interface, request: BT_CONST, value: 0, index, length: 40 };
        let raw = interface.control_in(c, Duration::from_millis(500)).wait().or_else(|e| gone("setup", e))?;
        if raw.len() < 40 {
            return gone("setup", "it does not speak gs_usb");
        }
        let word = |i: usize| u32::from_le_bytes(raw[4 * i..4 * i + 4].try_into().unwrap());
        let Some(t) = timing(word(1), word(3), word(5)) else { return gone("setup", "it cannot do 1 Mbit/s") };
        set(BITTIMING, 0, &t)?;

        let bulk = |a: u8| interface.descriptor().is_some_and(|d| d.endpoints().any(|e| e.address() == a));
        let (rx, tx) = (0x81, if bulk(0x02) { 0x02 } else { 0x01 });
        let mut from = interface.endpoint::<Bulk, In>(rx).or_else(|e| gone("setup", e))?;
        let to = interface.endpoint::<Bulk, Out>(tx).or_else(|e| gone("setup", e))?;
        let size = FRAME.next_multiple_of(from.max_packet_size().max(1));
        for _ in 0..LISTENING {
            from.submit(Buffer::new(size));
        }
        set(MODE, 0, &[1, 0])?;
        Ok(UsbCan { interface, from, to, waiting: 0, got: VecDeque::new() })
    }

    /// Takes in what the adapter has, waiting for the first of it. False: nothing came.
    fn pump(&mut self, timeout: Duration) -> Res<bool> {
        let (mut wait, mut any) = (timeout, false);
        while let Some(done) = self.from.wait_next_complete(wait) {
            match done.status {
                Ok(()) => {}
                Err(TransferError::Stall) => {
                    let _ = self.from.clear_halt().wait();
                }
                Err(e) => return gone("receiving", e),
            }
            for f in done.buffer[..done.actual_len].chunks_exact(FRAME) {
                let word = |i: usize| u32::from_le_bytes(f[i..i + 4].try_into().unwrap());
                if word(0) != RECEIVED {
                    self.waiting = self.waiting.saturating_sub(1);
                } else if f[8] == 8 && [ID_STAT, ID_REPLY].contains(&word(4)) {
                    self.got.push_back((word(4), f[12..20].try_into().unwrap()));
                }
            }
            self.from.submit(done.buffer);
            (wait, any) = (Duration::ZERO, true);
        }
        Ok(any)
    }

    fn clear_sent(&mut self) -> Res<()> {
        while self.to.pending() > 0 {
            let Some(done) = self.to.wait_next_complete(Duration::ZERO) else { break };
            if let Err(e) = done.status {
                return gone("sending", e);
            }
        }
        Ok(())
    }
}

impl Bus for UsbCan {
    fn send(&mut self, id: u32, data: &[u8], wait: bool) -> Res<()> {
        self.clear_sent()?;
        let end = Instant::now() + Duration::from_millis(1000);
        while self.waiting >= IN_FLIGHT {
            self.pump(if wait { Duration::from_millis(20) } else { Duration::ZERO })?;
            if self.waiting >= IN_FLIGHT {
                if !wait {
                    return Ok(());
                }
                if Instant::now() > end {
                    // Nobody on the bus says "received". Start clean, or these would come out much later.
                    let c = |on: u32| ControlOut { control_type: ControlType::Vendor, recipient: Recipient::Interface, request: MODE, value: 0, index: self.interface.interface_number() as u16, data: if on == 1 { &[1, 0, 0, 0, 0, 0, 0, 0] } else { &[0; 8] } };
                    for on in [0, 1] {
                        self.interface.control_out(c(on), Duration::from_millis(500)).wait().or_else(|e| gone("restart", e))?;
                    }
                    self.waiting = 0;
                    return talon("The CAN bus is stuck: check the wires and the amp's power");
                }
            }
        }
        let mut f = [0u8; FRAME];
        f[0..4].copy_from_slice(&1u32.to_le_bytes());
        f[4..8].copy_from_slice(&id.to_le_bytes());
        f[8] = data.len() as u8;
        f[12..12 + data.len()].copy_from_slice(data);
        self.to.submit(Buffer::from(&f[..]));
        self.waiting += 1;
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Res<Option<(u32, [u8; 8])>> {
        let end = Instant::now() + timeout;
        loop {
            if let Some(f) = self.got.pop_front() {
                return Ok(Some(f));
            }
            let left = end.saturating_duration_since(Instant::now());
            if !self.pump(left)? && Instant::now() >= end {
                return Ok(None);
            }
        }
    }
}

impl Drop for UsbCan {
    fn drop(&mut self) {
        let c = ControlOut { control_type: ControlType::Vendor, recipient: Recipient::Interface, request: MODE, value: 0, index: self.interface.interface_number() as u16, data: &[0; 8] };
        let _ = self.interface.control_out(c, Duration::from_millis(200)).wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_megabit() {
        for clock in [48_000_000, 80_000_000, 36_000_000, 170_000_000, 16_000_000] {
            let [prop, p1, p2, sjw, brp] = timing(clock, 16, 8).unwrap();
            let quanta = 1 + prop + p1 + p2;
            assert_eq!(clock / brp / quanta, 1_000_000, "{clock}");
            let point = (1 + prop + p1) as f64 / quanta as f64;
            assert!((point - 0.75).abs() < 0.06 && prop >= 1 && p1 >= 1 && sjw <= p2, "{clock}: {point}");
        }
        assert_eq!(timing(48_000_000, 16, 8).unwrap()[4], 2.max(timing(48_000_000, 16, 8).unwrap()[4]).min(4));
        assert!(timing(1_500_000, 16, 8).is_none());
    }

    /// Takes the real adapter away from Linux for some seconds: close the app first. Silent.
    /// cargo test adapter_on_this_pc -- --ignored
    #[test]
    #[ignore]
    fn adapter_on_this_pc() {
        let info = nusb::list_devices().wait().unwrap().find(|d| KNOWN.contains(&(d.vendor_id(), d.product_id()))).expect("no adapter");
        let dev = info.open().wait().unwrap();
        let mut can = UsbCan::new(dev.detach_and_claim_interface(0).wait().unwrap()).unwrap();
        // Reports of the Talon
        let (t, mut n) = (Instant::now(), 0);
        while t.elapsed() < Duration::from_secs(1) {
            if let Some((ID_STAT, d)) = can.recv(Duration::from_millis(100)).unwrap() {
                n += 1;
                assert_eq!(Status::parse(&d).unwrap().state, State::Off);
            }
        }
        // Sound frames, which the sleeping amp ignores, as fast as they go
        let (t, mut sent, mut heard) = (Instant::now(), 0, 0);
        while t.elapsed() < Duration::from_secs(3) {
            for _ in 0..100 {
                can.send(ID_AUDIO, &[0; 8], true).unwrap();
            }
            sent += 100;
            while can.recv(Duration::ZERO).unwrap().is_some() {
                heard += 1;
            }
        }
        let rate = sent as f64 / t.elapsed().as_secs_f64();
        drop(can);
        drop(dev);
        println!("{n} reports in 1 s, {rate:.0} frames/s sent (5714 needed), {heard} reports meanwhile");
        assert!((45..=55).contains(&n) && rate > 6500.0 && heard > 130);
    }
}
