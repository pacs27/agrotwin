//! The `modbus/write@1` sink: the values of a layer to the holding registers of a Modbus TCP
//! device (a PLC, an irrigation controller), with function 16, Write Multiple Registers.
//!
//! A device is written `modbus://<host>:<port>`; `<host>:<port>` and `<host>` (port 502) are
//! read too (design invariant 5, one language). Its options:
//!
//! - `register`: the address of the first register, 0 to 65535 (default 0). The values go to
//!   consecutive registers: one per zone in the order of the zones, one per cell row by row, or
//!   one for a layer with a single value.
//! - `unit`: the unit identifier of the device, 0 to 255 (default 1).
//! - `scale`: the values are multiplied by it and rounded (default 1); `scale: 10` writes
//!   12.3 mm as 123.
//! - `value`: written as is (not scaled) instead of the layer's values, and only to the registers whose value holds
//!   (neither 0 nor nodata); the others are left as they are. `on: dry` with `value: 1` opens
//!   the valve of each dry sector and touches no other.
//!
//! A register holds 0 to 65535; a negative value down to -32768 is written in two's complement.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::exec::{Code, Error};

/// Registers one request may write (the protocol's limit for function 16).
const MAX_REGISTERS: usize = 123;
const TIMEOUT: Duration = Duration::from_secs(5);

/// A Modbus TCP device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub host: String,
    pub port: u16,
}

impl Device {
    /// Reads `modbus://<host>:<port>`, `<host>:<port>` or `<host>`. `Err` says what to write.
    pub fn parse(uri: &str) -> Result<Device, String> {
        let help = "write `modbus://<host>:<port>`, e.g. `modbus://192.168.1.50:502`";
        let rest = match uri.trim().split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("modbus") => rest,
            Some((scheme, _)) => return Err(format!("`{scheme}://` is not Modbus TCP; {help}")),
            None => uri.trim(),
        };
        if rest.contains('/') || rest.contains('?') {
            return Err(format!(
                "`{uri}` has a path; the first register is the option `register`; {help}"
            ));
        }
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) => {
                let port = port
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(|| format!("`{port}` in `{uri}` is not a port; {help}"))?;
                (host, port)
            }
            None => (rest, 502),
        };
        if host.is_empty() || host.contains(':') {
            return Err(format!("`{uri}` names no host; {help}"));
        }
        Ok(Device {
            host: host.to_ascii_lowercase(),
            port,
        })
    }

    pub fn canonical(&self) -> String {
        format!("modbus://{}:{}", self.host, self.port)
    }
}

fn failed(detail: String, fix: &str) -> Error {
    Error {
        code: Code::BadInput,
        detail,
        fix: fix.to_string(),
    }
}

/// How values become registers (the options in the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Encoding {
    pub register: u16,
    pub scale: f64,
    pub value: Option<f64>,
}

impl Default for Encoding {
    fn default() -> Self {
        Encoding {
            register: 0,
            scale: 1.0,
            value: None,
        }
    }
}

fn word(x: f64, what: &str) -> Result<u16, Error> {
    let r = x.round();
    if !(-32768.0..=65535.0).contains(&r) {
        return Err(failed(
            format!("{what} is {r} once scaled, and a register holds -32768 to 65535"),
            "change `scale` so the values fit, or clip the layer",
        ));
    }
    Ok(if r < 0.0 { r as i16 as u16 } else { r as u16 })
}

/// The runs of consecutive registers to write: `(first address, words)`.
pub fn registers(values: &[f64], e: &Encoding) -> Result<Vec<(u16, Vec<u16>)>, Error> {
    if usize::from(e.register) + values.len() > 65536 {
        return Err(failed(
            format!(
                "{} values from register {} run past the last register, 65535",
                values.len(),
                e.register
            ),
            "start at a lower `register`, or write fewer values (per zone)",
        ));
    }
    let mut runs: Vec<(u16, Vec<u16>)> = Vec::new();
    let mut open = false;
    for (i, v) in values.iter().enumerate() {
        let what = format!("value {i} ({v})");
        let w = match e.value {
            Some(x) if *v != 0.0 && !v.is_nan() => Some(word(x, &what)?),
            Some(_) => None,
            None if v.is_nan() => {
                return Err(failed(
                    format!("value {i} has no data, and a register needs a number"),
                    "fill the layer's gaps, or write `value:` only where it holds",
                ))
            }
            None => Some(word(v * e.scale, &what)?),
        };
        match w {
            Some(w) if open && runs.last().is_some_and(|r| r.1.len() < MAX_REGISTERS) => {
                runs.last_mut().expect("open").1.push(w)
            }
            Some(w) => {
                runs.push((e.register + i as u16, vec![w]));
                open = true;
            }
            None => open = false,
        }
    }
    Ok(runs)
}

/// Writes `values` (see [`registers`]) to `device`, unit `unit`.
pub fn write(device: &Device, unit: u8, values: &[f64], e: &Encoding) -> Result<(), Error> {
    let runs = registers(values, e)?;
    if runs.is_empty() {
        return Ok(());
    }
    let unreachable = |e: std::io::Error| {
        failed(
            format!("cannot reach {}: {e}", device.canonical()),
            "check that the device is on, its address and port, and that this machine can reach it",
        )
    };
    // A name can resolve to several addresses (`localhost`: ::1 and 127.0.0.1); the first that
    // answers is the device.
    let mut last: std::io::Error = std::io::ErrorKind::NotFound.into();
    let mut stream = None;
    for addr in (device.host.as_str(), device.port)
        .to_socket_addrs()
        .map_err(unreachable)?
    {
        match TcpStream::connect_timeout(&addr, TIMEOUT) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = e,
        }
    }
    let mut stream = stream.ok_or_else(|| unreachable(last))?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .map_err(unreachable)?;
    stream
        .set_write_timeout(Some(TIMEOUT))
        .map_err(unreachable)?;
    for (n, (start, words)) in runs.iter().enumerate() {
        write_run(&mut stream, n as u16 + 1, unit, *start, words).map_err(|e| match e {
            Sent::Io(e) => unreachable(e),
            Sent::Refused(detail) => failed(
                format!(
                    "{} refused registers {start}..: {detail}",
                    device.canonical()
                ),
                "check `register` and `unit` against the device's register map",
            ),
        })?;
    }
    Ok(())
}

enum Sent {
    Io(std::io::Error),
    Refused(String),
}

fn write_run(
    stream: &mut TcpStream,
    transaction: u16,
    unit: u8,
    start: u16,
    words: &[u16],
) -> Result<(), Sent> {
    let count = words.len() as u16;
    let mut pdu = vec![0x10];
    pdu.extend_from_slice(&start.to_be_bytes());
    pdu.extend_from_slice(&count.to_be_bytes());
    pdu.push((words.len() * 2) as u8);
    for w in words {
        pdu.extend_from_slice(&w.to_be_bytes());
    }
    let mut frame = Vec::with_capacity(7 + pdu.len());
    frame.extend_from_slice(&transaction.to_be_bytes());
    frame.extend_from_slice(&0u16.to_be_bytes()); // protocol: Modbus
    frame.extend_from_slice(&(pdu.len() as u16 + 1).to_be_bytes());
    frame.push(unit);
    frame.extend_from_slice(&pdu);
    stream.write_all(&frame).map_err(Sent::Io)?;

    let mut header = [0u8; 7];
    stream.read_exact(&mut header).map_err(Sent::Io)?;
    let len = usize::from(u16::from_be_bytes([header[4], header[5]]));
    if !(2..=254).contains(&len) {
        return Err(Sent::Refused(format!("a reply of length {len}")));
    }
    let mut reply = vec![0u8; len - 1];
    stream.read_exact(&mut reply).map_err(Sent::Io)?;
    if u16::from_be_bytes([header[0], header[1]]) != transaction {
        return Err(Sent::Refused("a reply to another request".to_string()));
    }
    match reply.as_slice() {
        [0x10, a, b, c, d]
            if u16::from_be_bytes([*a, *b]) == start && u16::from_be_bytes([*c, *d]) == count =>
        {
            Ok(())
        }
        [0x90, code, ..] => Err(Sent::Refused(exception(*code))),
        other => Err(Sent::Refused(format!("an unexpected reply {other:02x?}"))),
    }
}

fn exception(code: u8) -> String {
    let name = match code {
        1 => "illegal function",
        2 => "illegal data address",
        3 => "illegal data value",
        4 => "server device failure",
        6 => "server device busy",
        _ => "exception",
    };
    format!("{name} (code {code})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_has_one_spelling_out_and_many_in() {
        for (written, canonical) in [
            ("modbus://192.168.1.50:4001", "modbus://192.168.1.50:4001"),
            ("192.168.1.50:4001", "modbus://192.168.1.50:4001"),
            ("192.168.1.50", "modbus://192.168.1.50:502"),
            ("MODBUS://PLC.local", "modbus://plc.local:502"),
        ] {
            let d = Device::parse(written).unwrap();
            assert_eq!(d.canonical(), canonical, "{written}");
            assert_eq!(Device::parse(canonical).unwrap(), d);
        }
        for bad in [
            "http://plc:502",
            "modbus://plc:502/40001",
            "plc:0",
            "plc:http",
            ":502",
            "",
        ] {
            assert!(Device::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn values_become_runs_of_registers() {
        let e = Encoding {
            register: 100,
            scale: 10.0,
            value: None,
        };
        assert_eq!(
            registers(&[1.23, -0.5, 6553.5], &e).unwrap(),
            [(100, vec![12, 65531, 65535])]
        );
        assert!(registers(&[6553.6], &e).is_err());
        assert!(registers(&[f64::NAN], &e).is_err());
        // `value` only where the layer holds; the gaps split the runs.
        let open = Encoding {
            value: Some(1.0),
            scale: 1.0,
            ..e
        };
        assert_eq!(
            registers(&[1.0, 1.0, 0.0, f64::NAN, 1.0], &open).unwrap(),
            [(100, vec![1, 1]), (104, vec![1])]
        );
        // More than one request can carry.
        let many = registers(&vec![1.0; 130], &Encoding::default()).unwrap();
        assert_eq!(
            many.iter().map(|r| (r.0, r.1.len())).collect::<Vec<_>>(),
            [(0, 123), (123, 7)]
        );
        let late = Encoding {
            register: 65535,
            ..Encoding::default()
        };
        assert!(registers(&[1.0, 2.0], &late).is_err());
    }
}
