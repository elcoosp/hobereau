//! The native install path (HM-89 A3, spike S6 go — see
//! `docs/adr/0028-s6-physical-devices-from-linux.md`): the real
//! usbmuxd/AFC/`installation_proxy` wire protocol, layer by layer.
//!
//! The protocol facts below are the documented wire shapes (verified
//! against the public reference implementations this session — see the
//! fixture provenance):
//!
//! - **usbmuxd** (the host↔daemon pipe, `/var/run/usbmuxd`): a 16-byte
//!   little-endian header `{u32 total_length, u32 version, u32 message,
//!   u32 tag}`; version 1 is the plist protocol, message 8 is a PLIST
//!   message, and the payload is a binary plist whose request dicts
//!   carry `{"MessageType": "Listen"/"Connect", "ClientVersionString",
//!   "ProgName", "kLibUSBMuxVersion": 3}`; the daemon answers
//!   `{"MessageType": "Result", "Number": 0}` and a successful Connect
//!   turns the pipe into a raw passthrough to the device port.
//! - **AFC** (the staging file service): a 40-byte little-endian header
//!   `{magic "CFA6LPAA", u64 entire_length, u64 this_length, u64
//!   packet_num, u64 operation}`; the staging write rides
//!   `FileRefOpen` (0x0D, mode `WR` = 4) → `FileRefOpenResult` (0x0E,
//!   the u64 handle) → `FileRefWrite` (0x10, u64 handle + bytes) →
//!   `FileRefClose` (0x14), with `Status` (0x01) packets carrying the
//!   u64 `AfcError` (0 = success).
//! - **`installation_proxy`** (the install service): the lockdown plist
//!   framing (a u32 *big*-endian length + a binary plist); the request
//!   `{"Command": "Install", "PackagePath": ..., "ClientOptions": {}}`
//!   streams `{"Status": "Percent", "PercentComplete": n}` updates and
//!   ends in `{"Status": "Complete"}`; an error carries `{"Error":
//!   ..., "ErrorDescription": ...}`.
//!
//! The daemon socket edge ([`UsbmuxdSocketLink`]) opens the real
//! `/var/run/usbmuxd` Unix-domain socket — the syscall runs where the
//! daemon exists. The T2 lane rides the [`ReplayLink`]: the recorded
//! frame log replays the protocol bytes and the installer must emit
//! byte-identical requests (the protocol-replay fake the pin names).
//!
//! Plan pin, quoted verbatim from `milestones/HM-89.md`:
//!
//! > **A3** "If go: the native backend installs an .ipa through
//! > usbmux/AFC/installation_proxy against a protocol-replay fake; if
//! > no-go the ADR records the gap."

use std::collections::VecDeque;
use std::path::Path;

use hbr_resources::PlistValue;

use crate::error::{DeviceError, DeviceResult};

/// The usbmuxd daemon pipe path (the documented socket the native path
/// opens on macOS and Linux hosts with usbmuxd).
pub const USBMUXD_PIPE: &str = "/var/run/usbmuxd";

/// The usbmuxd plist protocol version the daemon speaks (version 1).
const USBMUXD_VERSION_PLIST: u32 = 1;
/// The usbmuxd PLIST message type (the plist-capable protocol).
const USBMUXD_MSG_PLIST: u32 = 8;
/// The usbmuxd header length (four little-endian u32s).
const USBMUXD_HEADER_LEN: usize = 16;
/// The AFC packet header length (the 40-byte documented header).
const AFC_HEADER_LEN: usize = 40;
/// The AFC magic (`CFA6LPAA`).
const AFC_MAGIC: &[u8; 8] = b"CFA6LPAA";
/// AFC `Status` opcode (the u64 `AfcError` payload).
const AFC_OP_STATUS: u64 = 0x01;
/// AFC `FileRefOpen` opcode.
const AFC_OP_FILE_OPEN: u64 = 0x0D;
/// AFC `FileRefOpenResult` opcode.
const AFC_OP_FILE_OPEN_RES: u64 = 0x0E;
/// AFC `FileRefWrite` opcode.
const AFC_OP_WRITE: u64 = 0x10;
/// AFC `FileRefClose` opcode.
const AFC_OP_FILE_CLOSE: u64 = 0x14;
/// AFC open mode `WR` (`O_RDWR | O_CREAT | O_TRUNC`).
const AFC_FOPEN_WR: u64 = 4;
/// AFC success (`AfcError::SUCCESS`).
const AFC_ERROR_SUCCESS: u64 = 0;
/// The lockdown plist framing prefix (a u32 big-endian length).
const LOCKDOWN_LENGTH_PREFIX: usize = 4;
/// The staging directory the AFC upload targets (the documented
/// `installation_proxy` staging path).
pub const PUBLIC_STAGING: &str = "/PublicStaging";

/// The byte-stream link a native session rides: the raw bytes of one
/// usbmuxd daemon pipe (and, after a Connect, the device port
/// passthrough on the same pipe).
pub trait DeviceLink {
    /// Sends the bytes (one request frame).
    ///
    /// # Errors
    ///
    /// [`DeviceError::UsbmuxdLinkFailed`] when the link refuses.
    fn send(&mut self, bytes: &[u8]) -> DeviceResult<()>;

    /// Receives the next frame's bytes.
    ///
    /// # Errors
    ///
    /// [`DeviceError::UsbmuxdLinkFailed`] when the link has no frame.
    fn recv(&mut self) -> DeviceResult<Vec<u8>>;
}

/// The real daemon link: a Unix-domain socket to [`USBMUXD_PIPE`]. The
/// syscall runs on hosts where the daemon exists; elsewhere the typed
/// link refusal names the missing pipe.
pub struct UsbmuxdSocketLink {
    socket: std::os::unix::net::UnixStream,
}

impl UsbmuxdSocketLink {
    /// Opens the daemon socket (`connect(2)` on [`USBMUXD_PIPE`]).
    ///
    /// # Errors
    ///
    /// [`DeviceError::UsbmuxdLinkFailed`] when the socket does not
    /// exist or the connect fails (the sandbox hosts carry no daemon —
    /// the refusal is the honest "not runnable here", the replay lane
    /// carries the protocol behavior).
    pub fn connect() -> DeviceResult<Self> {
        let socket = std::os::unix::net::UnixStream::connect(USBMUXD_PIPE).map_err(|error| {
            DeviceError::UsbmuxdLinkFailed {
                detail: format!("{USBMUXD_PIPE} does not connect: {error}"),
            }
        })?;
        Ok(Self { socket })
    }
}

impl DeviceLink for UsbmuxdSocketLink {
    fn send(&mut self, bytes: &[u8]) -> DeviceResult<()> {
        use std::io::Write;
        self.socket
            .write_all(bytes)
            .map_err(|error| DeviceError::UsbmuxdLinkFailed {
                detail: format!("the daemon pipe does not write: {error}"),
            })
    }

    fn recv(&mut self) -> DeviceResult<Vec<u8>> {
        // The daemon frames everything: read the 16-byte header, take
        // the total length, read the remainder.
        use std::io::Read;
        let mut header = [0u8; USBMUXD_HEADER_LEN];
        self.socket
            .read_exact(&mut header)
            .map_err(|error| DeviceError::UsbmuxdLinkFailed {
                detail: format!("the daemon header does not read: {error}"),
            })?;
        let total = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
        if !(USBMUXD_HEADER_LEN..=(1 << 20)).contains(&total) {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!("the daemon header names an implausible length {total}"),
            });
        }
        let mut rest = vec![0u8; total - USBMUXD_HEADER_LEN];
        self.socket
            .read_exact(&mut rest)
            .map_err(|error| DeviceError::UsbmuxdLinkFailed {
                detail: format!("the daemon payload does not read: {error}"),
            })?;
        let mut frame = header.to_vec();
        frame.extend_from_slice(&rest);
        Ok(frame)
    }
}

/// The replay direction: which side the recorded frame belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameDirection {
    /// The host sent this frame (the installer's request).
    Host,
    /// The device (or daemon on the device's behalf) sent this frame.
    Device,
}

/// The protocol-replay link: the recorded frame log
/// (`fixtures/device/usbmux-install.json`, an ordered host/device frame
/// log) drives the byte-exact replay. A `send` must match the next
/// recorded host frame byte-for-byte; a `recv` returns the next
/// recorded device frame.
pub struct ReplayLink {
    frames: VecDeque<(FrameDirection, Vec<u8>)>,
    /// The replay position (the mismatch diagnostics name it).
    position: usize,
    /// The fault injection: when set, the last device frame (the
    /// install completion status) is replaced by this error name.
    fault_install_error: Option<String>,
}

impl ReplayLink {
    /// Parses the recorded frame log: `{"frames": [{"dir": "host" |
    /// "device", "bytes": "<base64>"}]}` in session order.
    ///
    /// # Errors
    ///
    /// [`DeviceError::UsbmuxdLinkFailed`] when the log does not read as
    /// the documented shape.
    pub fn from_frame_log(log: &str) -> DeviceResult<Self> {
        crate::check_json_size(log.len())
            .map_err(|detail| DeviceError::UsbmuxdLinkFailed { detail })?;
        let value: serde_json::Value =
            serde_json::from_str(log).map_err(|error| DeviceError::UsbmuxdLinkFailed {
                detail: format!("the frame log does not parse as JSON: {error}"),
            })?;
        let frames_json = value
            .get("frames")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| DeviceError::UsbmuxdLinkFailed {
                detail: "the frame log carries no frames array".to_owned(),
            })?;
        let mut frames = VecDeque::new();
        for (index, frame) in frames_json.iter().enumerate() {
            let dir = frame.get("dir").and_then(serde_json::Value::as_str).ok_or(
                DeviceError::UsbmuxdLinkFailed {
                    detail: format!("frame {index} carries no dir"),
                },
            )?;
            let direction = match dir {
                "host" => FrameDirection::Host,
                "device" => FrameDirection::Device,
                other => {
                    return Err(DeviceError::UsbmuxdLinkFailed {
                        detail: format!("frame {index} carries the unknown dir {other:?}"),
                    });
                }
            };
            let bytes_b64 = frame
                .get("bytes")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| DeviceError::UsbmuxdLinkFailed {
                    detail: format!("frame {index} carries no bytes"),
                })?;
            let bytes = b64_decode(bytes_b64).map_err(|error| DeviceError::UsbmuxdLinkFailed {
                detail: format!("frame {index} carries an unreadable base64 body: {error}"),
            })?;
            frames.push_back((direction, bytes));
        }
        Ok(Self {
            frames,
            position: 0,
            fault_install_error: None,
        })
    }

    /// Injects the installation error: the recorded completion status
    /// frame becomes the typed error the installer maps.
    #[must_use]
    pub fn fault_install_error(mut self, error_name: &str) -> Self {
        self.fault_install_error = Some(error_name.to_owned());
        self
    }

    /// The position the replay reached (for the mismatch diagnostics).
    #[must_use]
    pub fn position(&self) -> usize {
        self.position
    }
}

impl DeviceLink for ReplayLink {
    fn send(&mut self, bytes: &[u8]) -> DeviceResult<()> {
        let position = self.position;
        let Some((direction, expected)) = self.frames.front() else {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!("frame {position}: the installer sent past the recorded session"),
            });
        };
        if *direction != FrameDirection::Host {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!(
                    "frame {position}: the recorded session expects a device frame here"
                ),
            });
        }
        if bytes != expected.as_slice() {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!(
                    "frame {position}: the installer's request does not match the recorded \
                     protocol bytes ({} sent, {} recorded)",
                    bytes.len(),
                    expected.len()
                ),
            });
        }
        let _ = self.frames.pop_front();
        self.position += 1;
        Ok(())
    }

    fn recv(&mut self) -> DeviceResult<Vec<u8>> {
        let position = self.position;
        let Some((direction, bytes)) = self.frames.front() else {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!("frame {position}: the recorded session ended"),
            });
        };
        if *direction != FrameDirection::Device {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!("frame {position}: the recorded session expects a host frame here"),
            });
        }
        let mut bytes = bytes.clone();
        // The fault injection: the completion status (the last device
        // frame) becomes the error status.
        if self.frames.len() == 1
            && let Some(error_name) = self.fault_install_error.clone()
        {
            bytes = lockdown_frame(&install_error_status(&error_name));
        }
        let _ = self.frames.pop_front();
        self.position += 1;
        Ok(bytes)
    }
}

/// The native install report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeInstallReport {
    /// The device-side staging path the .ipa uploaded to.
    pub staged_path: String,
    /// The staged byte count (the AFC write's length).
    pub staged_bytes: u64,
    /// The percent-complete trail the install streamed, in order.
    pub progress: Vec<u8>,
    /// Whether the stream ended in the `Complete` status.
    pub complete: bool,
}

/// The native installer: the usbmuxd plist session, the AFC staging
/// write, the `installation_proxy` install stream — the three protocol
/// layers the pin names, over any [`DeviceLink`].
///
/// The service ports ride the constructor: on the real lane the host's
/// lockdown session learns them (`StartService`); the session
/// establishment itself is the ADR-0028 boundary (the pair/SSL layer is
/// the host's lockdown job, the ADR names it the native path's
/// follow-on). The replay fixture pins the ports of the recorded
/// session.
pub struct NativeInstaller<L: DeviceLink> {
    link: L,
    device_id: u32,
    afc_port: u16,
    install_port: u16,
}

impl<L: DeviceLink> NativeInstaller<L> {
    /// Builds the installer over `link` for `device_id` (the usbmuxd
    /// device id) and the two service ports.
    #[must_use]
    pub fn new(link: L, device_id: u32, afc_port: u16, install_port: u16) -> Self {
        Self {
            link,
            device_id,
            afc_port,
            install_port,
        }
    }

    /// Installs the .ipa: stage it over AFC into
    /// `/PublicStaging/<name>`, then drive the `installation_proxy`
    /// `Install` to completion.
    ///
    /// # Errors
    ///
    /// [`DeviceError::UsbmuxdLinkFailed`] when the link or the daemon
    /// rejects a frame; [`DeviceError::InstallProxyFailed`] when the
    /// AFC staging or the install stream reports an error.
    pub fn install(&mut self, ipa: &[u8], name: &str) -> DeviceResult<NativeInstallReport> {
        if name.is_empty() || name.contains('/') {
            return Err(DeviceError::InstallProxyFailed {
                detail: format!("the staging name {name:?} is not a plain file name"),
            });
        }
        let staged_path = format!("{PUBLIC_STAGING}/{name}");
        // 1. The usbmuxd plist session: Listen (the daemon answers
        //    Result 0), then Connect for the AFC port (Result 0 turns
        //    the pipe into the device passthrough).
        self.mux_plist_request("Listen", None, None, 1)?;
        self.expect_mux_result(0, "Listen")?;
        self.mux_plist_request("Connect", Some(self.device_id), Some(self.afc_port), 2)?;
        self.expect_mux_result(0, "Connect(afc)")?;

        // 2. The AFC staging write: open the staging file, write the
        //    .ipa bytes, close.
        let handle = self.afc_open(&staged_path, 1)?;
        self.afc_write(handle, ipa, 2)?;
        self.afc_close(handle, 3)?;

        // 3. Reconnect for the installation_proxy port.
        self.mux_plist_request("Connect", Some(self.device_id), Some(self.install_port), 3)?;
        self.expect_mux_result(0, "Connect(installation_proxy)")?;

        // 4. The install stream: the lockdown-framed Install request,
        //    then the percent/complete statuses.
        let request = PlistValue::Dictionary(
            [
                (
                    "Command".to_owned(),
                    PlistValue::String("Install".to_owned()),
                ),
                (
                    "ClientOptions".to_owned(),
                    PlistValue::Dictionary(std::collections::BTreeMap::default()),
                ),
                (
                    "PackagePath".to_owned(),
                    PlistValue::String(staged_path.clone()),
                ),
            ]
            .into_iter()
            .collect(),
        );
        let bytes = lockdown_frame(&request);
        self.link.send(&bytes)?;
        let mut report = self.read_install_stream()?;
        report.staged_path = staged_path;
        report.staged_bytes = ipa.len() as u64;
        Ok(report)
    }

    /// Sends a usbmuxd plist request: the 16-byte header (version 1,
    /// message 8) over the binary-plist dict payload.
    fn mux_plist_request(
        &mut self,
        message: &str,
        device_id: Option<u32>,
        port: Option<u16>,
        tag: u32,
    ) -> DeviceResult<()> {
        let mut dict = [
            (
                "ClientVersionString".to_owned(),
                PlistValue::String("hobereau".to_owned()),
            ),
            (
                "MessageType".to_owned(),
                PlistValue::String(message.to_owned()),
            ),
            (
                "ProgName".to_owned(),
                PlistValue::String("hobereau".to_owned()),
            ),
            ("kLibUSBMuxVersion".to_owned(), PlistValue::Integer(3)),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<String, PlistValue>>();
        if let Some(device_id) = device_id {
            dict.insert(
                "DeviceID".to_owned(),
                PlistValue::Integer(i64::from(device_id)),
            );
        }
        if let Some(port) = port {
            // The plist protocol passes the port as the plain host-order
            // integer (the binary protocol network-orders it instead —
            // pymobiledevice3's `MuxPlistConnection._connect`).
            dict.insert(
                "PortNumber".to_owned(),
                PlistValue::Integer(i64::from(port)),
            );
        }
        let payload = write_plist(&PlistValue::Dictionary(dict))?;
        let total = u32::try_from(USBMUXD_HEADER_LEN + payload.len()).map_err(|_| {
            DeviceError::UsbmuxdLinkFailed {
                detail: "the plist payload does not fit the usbmuxd length field".to_owned(),
            }
        })?;
        let mut frame = Vec::with_capacity(total as usize);
        frame.extend_from_slice(&total.to_le_bytes());
        frame.extend_from_slice(&USBMUXD_VERSION_PLIST.to_le_bytes());
        frame.extend_from_slice(&USBMUXD_MSG_PLIST.to_le_bytes());
        frame.extend_from_slice(&tag.to_le_bytes());
        frame.extend_from_slice(&payload);
        self.link.send(&frame)
    }

    /// Reads the daemon's plist reply and asserts the Result number.
    fn expect_mux_result(&mut self, expected: u32, request: &str) -> DeviceResult<()> {
        let frame = self.link.recv()?;
        let total = u32::from_le_bytes([
            frame.first().copied().unwrap_or(0),
            frame.get(1).copied().unwrap_or(0),
            frame.get(2).copied().unwrap_or(0),
            frame.get(3).copied().unwrap_or(0),
        ]) as usize;
        if frame.len() < USBMUXD_HEADER_LEN + 8 || total != frame.len() {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!(
                    "the {request} reply is not a well-formed usbmuxd plist frame \
                     ({} bytes, header names {total})",
                    frame.len()
                ),
            });
        }
        let payload = parse_plist(&frame[USBMUXD_HEADER_LEN..], "usbmuxd-result")?;
        let message_type = plist_string(&payload, "MessageType").ok_or_else(|| {
            DeviceError::UsbmuxdLinkFailed {
                detail: format!("the {request} reply carries no MessageType"),
            }
        })?;
        if message_type != "Result" {
            return Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!("the {request} reply is not a Result: {message_type}"),
            });
        }
        match plist_dict(&payload).and_then(|map| map.get("Number")) {
            Some(PlistValue::Integer(n)) if u32::try_from(*n) == Ok(expected) => Ok(()),
            Some(PlistValue::Integer(n)) => Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!("the {request} request was rejected: usbmuxd result {n}"),
            }),
            _ => Err(DeviceError::UsbmuxdLinkFailed {
                detail: format!("the {request} reply carries no Result number"),
            }),
        }
    }

    /// The AFC `FileRefOpen`: mode + `CSTRING` path payload, the reply
    /// carries the handle.
    fn afc_open(&mut self, path: &str, packet_num: u64) -> DeviceResult<u64> {
        let mut payload = AFC_FOPEN_WR.to_le_bytes().to_vec();
        payload.extend_from_slice(path.as_bytes());
        payload.push(0);
        let header = afc_header(AFC_HEADER_LEN + payload.len(), packet_num, AFC_OP_FILE_OPEN);
        self.link.send(&header)?;
        self.link.send(&payload)?;
        let reply_header = self.link.recv()?;
        if reply_header.len() < AFC_HEADER_LEN {
            return Err(DeviceError::InstallProxyFailed {
                detail: format!(
                    "the AFC open reply is {} bytes, shorter than the 40-byte header",
                    reply_header.len()
                ),
            });
        }
        let operation = u64::from_le_bytes(
            reply_header[32..40]
                .try_into()
                .expect("the 8-byte op slice is exact"),
        );
        if operation != AFC_OP_FILE_OPEN_RES {
            return Err(DeviceError::InstallProxyFailed {
                detail: format!("the AFC open reply carries the unexpected op 0x{operation:x}"),
            });
        }
        let reply_payload = reply_header[AFC_HEADER_LEN..].to_vec();
        let handle = match reply_payload.len() {
            8 => u64::from_le_bytes(
                reply_payload[..8]
                    .try_into()
                    .expect("the 8-byte handle slice is exact"),
            ),
            other => {
                return Err(DeviceError::InstallProxyFailed {
                    detail: format!(
                        "the AFC open reply carries a {other}-byte payload, the handle is 8"
                    ),
                });
            }
        };
        Ok(handle)
    }

    /// The AFC `FileRefWrite`: the handle + the file bytes.
    fn afc_write(&mut self, handle: u64, data: &[u8], packet_num: u64) -> DeviceResult<()> {
        let mut payload = handle.to_le_bytes().to_vec();
        payload.extend_from_slice(data);
        let header = afc_header(AFC_HEADER_LEN + payload.len(), packet_num, AFC_OP_WRITE);
        self.link.send(&header)?;
        self.link.send(&payload)?;
        self.expect_afc_status(packet_num, "the AFC write")
    }

    /// The AFC `FileRefClose`: the handle.
    fn afc_close(&mut self, handle: u64, packet_num: u64) -> DeviceResult<()> {
        let payload = handle.to_le_bytes().to_vec();
        let header = afc_header(
            AFC_HEADER_LEN + payload.len(),
            packet_num,
            AFC_OP_FILE_CLOSE,
        );
        self.link.send(&header)?;
        self.link.send(&payload)?;
        self.expect_afc_status(packet_num, "the AFC close")
    }

    /// Reads the AFC Status reply (op 0x01) and asserts success.
    fn expect_afc_status(&mut self, packet_num: u64, step: &str) -> DeviceResult<()> {
        let reply = self.link.recv()?;
        if reply.len() < AFC_HEADER_LEN {
            return Err(DeviceError::InstallProxyFailed {
                detail: format!("{step} status is shorter than the 40-byte header"),
            });
        }
        let operation = u64::from_le_bytes(
            reply[32..40]
                .try_into()
                .expect("the 8-byte op slice is exact"),
        );
        let status_packet = u64::from_le_bytes(
            reply[24..32]
                .try_into()
                .expect("the 8-byte packet slice is exact"),
        );
        if operation != AFC_OP_STATUS || status_packet != packet_num {
            return Err(DeviceError::InstallProxyFailed {
                detail: format!(
                    "{step} status is not the Status op for packet {packet_num} \
                     (op 0x{operation:x}, packet {status_packet})"
                ),
            });
        }
        let error = u64::from_le_bytes(
            reply[AFC_HEADER_LEN..AFC_HEADER_LEN + 8]
                .try_into()
                .expect("the 8-byte status slice is exact"),
        );
        if error != AFC_ERROR_SUCCESS {
            return Err(DeviceError::InstallProxyFailed {
                detail: format!("{step} failed: the AFC status carried error code {error}"),
            });
        }
        Ok(())
    }

    /// Reads the installation stream: percent updates then the
    /// completion, an `Error` status maps typed.
    fn read_install_stream(&mut self) -> DeviceResult<NativeInstallReport> {
        let mut progress = Vec::new();
        loop {
            let frame = self.link.recv()?;
            let prefix = frame.get(..LOCKDOWN_LENGTH_PREFIX).ok_or_else(|| {
                DeviceError::InstallProxyFailed {
                    detail: "the install status frame is shorter than the 4-byte length prefix"
                        .to_owned(),
                }
            })?;
            let length = u32::from_be_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]) as usize;
            if frame.len() < LOCKDOWN_LENGTH_PREFIX + length {
                return Err(DeviceError::InstallProxyFailed {
                    detail: format!(
                        "the install status frame names {length} bytes but carries {}",
                        frame.len()
                    ),
                });
            }
            let payload = parse_plist(
                &frame[LOCKDOWN_LENGTH_PREFIX..LOCKDOWN_LENGTH_PREFIX + length],
                "installation-proxy",
            )?;
            if let Some(error) = plist_string(&payload, "Error") {
                let description = plist_string(&payload, "ErrorDescription")
                    .unwrap_or_else(|| "(no description)".to_owned());
                return Err(DeviceError::InstallProxyFailed {
                    detail: format!("the installation reported {error}: {description}"),
                });
            }
            match plist_string(&payload, "Status") {
                Some(status) if status == "Complete" => {
                    return Ok(NativeInstallReport {
                        staged_path: String::new(),
                        staged_bytes: 0,
                        progress,
                        complete: true,
                    });
                }
                Some(status) if status == "Percent" => {
                    let percent = match plist_dict(&payload)
                        .and_then(|map| map.get("PercentComplete"))
                    {
                        Some(PlistValue::Integer(n)) if (0..=100).contains(n) => {
                            match u8::try_from(*n) {
                                Ok(percent) => percent,
                                Err(_) => {
                                    return Err(DeviceError::InstallProxyFailed {
                                        detail: format!(
                                            "the PercentComplete {n} does not fit a byte"
                                        ),
                                    });
                                }
                            }
                        }
                        _ => {
                            return Err(DeviceError::InstallProxyFailed {
                                detail: "the Percent status carries no in-range PercentComplete"
                                    .to_owned(),
                            });
                        }
                    };
                    progress.push(percent);
                }
                Some(other) => {
                    return Err(DeviceError::InstallProxyFailed {
                        detail: format!("the install stream carried the unknown status {other:?}"),
                    });
                }
                None => {
                    return Err(DeviceError::InstallProxyFailed {
                        detail: "the install status frame carries no Status".to_owned(),
                    });
                }
            }
        }
    }
}

/// Builds the 40-byte little-endian AFC header.
fn afc_header(entire_length: usize, packet_num: u64, operation: u64) -> [u8; AFC_HEADER_LEN] {
    let mut header = [0u8; AFC_HEADER_LEN];
    header[..8].copy_from_slice(AFC_MAGIC);
    header[8..16].copy_from_slice(&(entire_length as u64).to_le_bytes());
    header[16..24].copy_from_slice(&(AFC_HEADER_LEN as u64).to_le_bytes());
    header[24..32].copy_from_slice(&packet_num.to_le_bytes());
    header[32..40].copy_from_slice(&operation.to_le_bytes());
    header
}

/// Frames a lockdown plist message: the u32 big-endian length prefix +
/// the binary plist.
fn lockdown_frame(value: &PlistValue) -> Vec<u8> {
    let payload = write_plist(value).unwrap_or_default();
    let mut frame = Vec::with_capacity(LOCKDOWN_LENGTH_PREFIX + payload.len());
    let length = u32::try_from(payload.len()).unwrap_or(u32::MAX);
    frame.extend_from_slice(&length.to_be_bytes());
    frame.extend_from_slice(&payload);
    frame
}

/// Builds the install error status the fault injection replays (the
/// documented `{"Error": ..., "ErrorDescription": ...}` shape).
fn install_error_status(error_name: &str) -> PlistValue {
    PlistValue::Dictionary(
        [
            (
                "Error".to_owned(),
                PlistValue::String(error_name.to_owned()),
            ),
            (
                "ErrorDescription".to_owned(),
                PlistValue::String(format!("{error_name} (fault injection)")),
            ),
        ]
        .into_iter()
        .collect(),
    )
}

/// Serializes the binary plist (the deterministic writer).
fn write_plist(value: &PlistValue) -> DeviceResult<Vec<u8>> {
    hbr_resources::write_binary_plist(value).map_err(|error| DeviceError::UsbmuxdLinkFailed {
        detail: format!("the protocol plist does not serialize: {error}"),
    })
}

/// Parses a protocol binary plist (the reader's path argument labels
/// the layer in its diagnostics).
fn parse_plist(bytes: &[u8], layer: &str) -> DeviceResult<PlistValue> {
    hbr_resources::parse_binary_plist(bytes, Path::new(layer)).map_err(|error| {
        DeviceError::UsbmuxdLinkFailed {
            detail: format!("the {layer} plist does not parse: {error}"),
        }
    })
}

/// Reads the dictionary payload out of a parsed protocol plist.
fn plist_dict(value: &PlistValue) -> Option<&std::collections::BTreeMap<String, PlistValue>> {
    match value {
        PlistValue::Dictionary(map) => Some(map),
        _ => None,
    }
}

/// Reads a string key out of a parsed protocol plist.
fn plist_string(value: &PlistValue, key: &str) -> Option<String> {
    match plist_dict(value).and_then(|map| map.get(key)) {
        Some(PlistValue::String(text)) => Some(text.clone()),
        _ => None,
    }
}

/// The RFC 4648 standard alphabet, padded. The frame log's compact
/// base64 keeps the recorded sessions diffable; a hand-rolled codec
/// stays within the no-new-dependency rule (the approved list carries
/// no base64 crate, and the codec is 40 pinned lines).
mod b64 {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    /// Encodes the bytes as the padded standard base64.
    ///
    /// # Panics
    ///
    /// Never: the index arithmetic stays inside the alphabet.
    #[cfg(test)]
    #[must_use]
    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = u32::from(chunk[0]);
            let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
            let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(ALPHABET[(triple >> 18 & 0x3F) as usize] as char);
            out.push(ALPHABET[(triple >> 12 & 0x3F) as usize] as char);
            out.push(if chunk.len() > 1 {
                ALPHABET[(triple >> 6 & 0x3F) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                ALPHABET[(triple & 0x3F) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    /// Decodes the standard base64 (padded or not). A body whose
    /// non-padding length is not 0, 2 or 3 mod 4 (i.e. a lone trailing
    /// character) is not base64.
    ///
    /// # Errors
    ///
    /// A textual error naming the offending character or the length.
    pub fn decode(text: &str) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(text.len() / 4 * 3);
        let mut buffer: u32 = 0;
        let mut bits = 0u32;
        let mut significant = 0usize;
        for (index, ch) in text.chars().enumerate() {
            if ch == '=' || ch == '\n' || ch == '\r' {
                continue;
            }
            let value = match ALPHABET.iter().position(|a| *a as char == ch) {
                Some(value) => u32::try_from(value).unwrap_or(0),
                None => return Err(format!("character {ch:?} at {index} is not base64")),
            };
            significant += 1;
            buffer = (buffer << 6) | value;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buffer >> bits & 0xFF) as u8);
            }
        }
        if significant % 4 == 1 {
            return Err(format!(
                "the base64 body carries a lone trailing character ({significant} significant)"
            ));
        }
        Ok(out)
    }
}

/// The base64 reader the frame log rides (the production side).
pub(crate) use b64::decode as b64_decode;
/// The base64 writer the fixture generator rides (test-only).
#[cfg(test)]
pub(crate) use b64::encode as b64_encode;

#[cfg(test)]
mod tests {
    use super::{
        AFC_HEADER_LEN, AFC_OP_FILE_CLOSE, AFC_OP_FILE_OPEN, AFC_OP_FILE_OPEN_RES, AFC_OP_STATUS,
        AFC_OP_WRITE, NativeInstaller, PUBLIC_STAGING, ReplayLink, USBMUXD_MSG_PLIST,
        USBMUXD_VERSION_PLIST, afc_header, b64_decode, b64_encode, lockdown_frame,
    };
    use crate::error::DeviceError;
    use hbr_resources::PlistValue;

    /// The recorded frame log (regenerated with `HBR_UPDATE_GOLDENS=1` by
    /// the generator test below — the generator rides the same builders
    /// the installer uses, so the replay stays byte-exact).
    const FRAME_LOG: &str = include_str!("../../../fixtures/device/usbmux-install.json");

    /// The staged .ipa bytes the fixture and the pin suite share.
    const IPA_BYTES: &[u8] = b"PK\x03\x04 runner.ipa bytes";

    /// The fixture generator: with `HBR_UPDATE_GOLDENS=1` this drives
    /// the installer's own protocol builders over a recording link and
    /// writes the frame log the replay replays. The recording link
    /// answers each request with the daemon/device behavior the
    /// reference implementations document (Result 0, the handle 1, the
    /// Status successes, the percent trail).
    #[test]
    fn the_frame_log_regenerates_from_the_protocol_builders() {
        if std::env::var("HBR_UPDATE_GOLDENS").as_deref() != Ok("1") {
            return;
        }
        let log = build_frame_log();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/device/usbmux-install.json");
        std::fs::write(&path, log).expect("the frame log writes");
    }

    /// Builds the recorded session: the installer drives its protocol
    /// builders over a recording link whose answers are the documented
    /// daemon/device behavior (Result 0, the handle 1, the Status
    /// successes, the percent trail then Complete). Every answer uses
    /// the same plist writer the installer uses, so the replay is
    /// byte-exact on both sides.
    fn build_frame_log() -> String {
        use hbr_resources::write_binary_plist;

        let afc_port: u16 = 49152;
        let install_port: u16 = 49153;
        let device_id: u32 = 2;

        // The full answer queue, in the order the installer's recvs
        // consume it: Listen Result, Connect(afc) Result, the AFC open
        // result (handle 1), the write status, the close status, the
        // Connect(install) Result, the percent trail, the Complete.
        let mux_result = |number: u32| -> Vec<u8> {
            let payload = write_binary_plist(&PlistValue::Dictionary(
                [
                    (
                        "MessageType".to_owned(),
                        PlistValue::String("Result".to_owned()),
                    ),
                    ("Number".to_owned(), PlistValue::Integer(i64::from(number))),
                ]
                .into_iter()
                .collect(),
            ))
            .expect("the reply plist serializes");
            let mut frame = Vec::new();
            let total = u32::try_from(16 + payload.len()).expect("the reply payload fits a u32");
            frame.extend_from_slice(&total.to_le_bytes());
            frame.extend_from_slice(&USBMUXD_VERSION_PLIST.to_le_bytes());
            frame.extend_from_slice(&USBMUXD_MSG_PLIST.to_le_bytes());
            frame.extend_from_slice(&0u32.to_le_bytes());
            frame.extend_from_slice(&payload);
            frame
        };
        let afc_open_res = || -> Vec<u8> {
            let mut frame = afc_header(AFC_HEADER_LEN + 8, 1, AFC_OP_FILE_OPEN_RES).to_vec();
            frame.extend_from_slice(&1u64.to_le_bytes());
            frame
        };
        let afc_status = |packet_num: u64| -> Vec<u8> {
            let mut frame = afc_header(AFC_HEADER_LEN + 8, packet_num, AFC_OP_STATUS).to_vec();
            frame.extend_from_slice(&0u64.to_le_bytes());
            frame
        };
        let percent = |n: u8| -> Vec<u8> {
            let payload = write_binary_plist(&PlistValue::Dictionary(
                [
                    (
                        "PercentComplete".to_owned(),
                        PlistValue::Integer(i64::from(n)),
                    ),
                    (
                        "Status".to_owned(),
                        PlistValue::String("Percent".to_owned()),
                    ),
                ]
                .into_iter()
                .collect(),
            ))
            .expect("the status plist serializes");
            let length = u32::try_from(payload.len()).expect("the status plist fits a u32");
            let mut frame = length.to_be_bytes().to_vec();
            frame.extend_from_slice(&payload);
            frame
        };
        let complete = || -> Vec<u8> {
            let payload = write_binary_plist(&PlistValue::Dictionary(
                [(
                    "Status".to_owned(),
                    PlistValue::String("Complete".to_owned()),
                )]
                .into_iter()
                .collect(),
            ))
            .expect("the status plist serializes");
            let length = u32::try_from(payload.len()).expect("the status plist fits a u32");
            let mut frame = length.to_be_bytes().to_vec();
            frame.extend_from_slice(&payload);
            frame
        };

        let mut link = RecordingLink {
            pending: vec![
                mux_result(0),
                mux_result(0),
                afc_open_res(),
                afc_status(2),
                afc_status(3),
                mux_result(0),
                percent(25),
                percent(50),
                percent(75),
                complete(),
            ],
            frames: Vec::new(),
        };
        {
            let mut installer = NativeInstaller::new(&mut link, device_id, afc_port, install_port);
            installer
                .install(IPA_BYTES, "Runner.ipa")
                .expect("the recording install completes");
        }
        let mut out = String::from("{\n  \"frames\": [\n");
        let rendered: Vec<String> = link
            .frames
            .iter()
            .map(|(host, bytes)| {
                let dir = if *host { "host" } else { "device" };
                format!(
                    "    {{\"dir\": {dir:?}, \"bytes\": {:?}}}",
                    b64_encode(bytes)
                )
            })
            .collect();
        out.push_str(&rendered.join(",\n"));
        out.push_str("\n  ]\n}\n");
        out
    }

    /// The recording link: records every frame the installer sends and
    /// answers with the pre-built documented queue.
    #[derive(Default)]
    struct RecordingLink {
        frames: Vec<(bool, Vec<u8>)>,
        pending: Vec<Vec<u8>>,
    }

    impl crate::native::DeviceLink for &mut RecordingLink {
        fn send(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
            self.frames.push((true, bytes.to_vec()));
            Ok(())
        }

        fn recv(&mut self) -> Result<Vec<u8>, DeviceError> {
            let bytes = self
                .pending
                .first()
                .ok_or(DeviceError::UsbmuxdLinkFailed {
                    detail: "the recording queue ran dry mid-session".to_owned(),
                })?
                .clone();
            self.pending.remove(0);
            self.frames.push((false, bytes.clone()));
            Ok(bytes)
        }
    }

    #[test]
    fn the_replay_installs_end_to_end() {
        let link = ReplayLink::from_frame_log(FRAME_LOG).expect("the frame log parses");
        let mut installer = NativeInstaller::new(link, 2, 49152, 49153);
        let report = installer
            .install(IPA_BYTES, "Runner.ipa")
            .expect("the replay install completes");
        assert_eq!(report.staged_path, format!("{PUBLIC_STAGING}/Runner.ipa"));
        assert_eq!(report.progress, vec![25u8, 50, 75]);
        assert!(report.complete);
    }

    #[test]
    fn the_afc_header_is_the_documented_40_byte_little_endian_shape() {
        let header = afc_header(48, 7, AFC_OP_FILE_OPEN);
        assert_eq!(&header[..8], b"CFA6LPAA");
        assert_eq!(
            u64::from_le_bytes(header[8..16].try_into().expect("exact")),
            48
        );
        assert_eq!(
            u64::from_le_bytes(header[16..24].try_into().expect("exact")),
            AFC_HEADER_LEN as u64
        );
        assert_eq!(
            u64::from_le_bytes(header[24..32].try_into().expect("exact")),
            7
        );
        assert_eq!(
            u64::from_le_bytes(header[32..40].try_into().expect("exact")),
            0xD
        );
    }

    #[test]
    fn the_lockdown_frame_prefixes_the_big_endian_length() {
        let value = PlistValue::Dictionary(
            [(
                "Status".to_owned(),
                PlistValue::String("Complete".to_owned()),
            )]
            .into_iter()
            .collect(),
        );
        let frame = lockdown_frame(&value);
        let length = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
        assert_eq!(frame.len(), 4 + length);
    }

    #[test]
    fn the_base64_codec_round_trips() {
        for bytes in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"abcd",
            &[0u8, 255, 10, 13][..],
            b"PK\x03\x04 runner.ipa bytes",
        ] {
            assert_eq!(b64_decode(&b64_encode(bytes)).expect("decodes"), bytes);
        }
        assert_eq!(b64_encode(b"abc"), "YWJj");
        assert_eq!(b64_encode(b"ab"), "YWI=");
        assert!(b64_decode("a").is_err(), "a lone character is not base64");
    }

    #[test]
    fn an_install_error_maps_typed() {
        let link = ReplayLink::from_frame_log(FRAME_LOG)
            .expect("the frame log parses")
            .fault_install_error("ApplicationVerificationFailed");
        let mut installer = NativeInstaller::new(link, 2, 49152, 49153);
        let err = installer
            .install(IPA_BYTES, "Runner.ipa")
            .expect_err("the faulted install refuses");
        match &err {
            DeviceError::InstallProxyFailed { detail } => {
                assert!(detail.contains("ApplicationVerificationFailed"));
            }
            other => panic!("expected InstallProxyFailed, got {other:?}"),
        }
        assert_eq!(err.diagnostic().code().raw(), 1619);
    }

    #[test]
    fn a_send_mismatch_names_the_frame_position() {
        let link = ReplayLink::from_frame_log(FRAME_LOG).expect("the frame log parses");
        let mut installer = NativeInstaller::new(link, 2, 60666, 49153);
        let err = installer
            .install(IPA_BYTES, "Runner.ipa")
            .expect_err("the wrong Connect port refuses");
        match &err {
            DeviceError::UsbmuxdLinkFailed { detail } => {
                assert!(detail.contains("does not match the recorded protocol bytes"));
            }
            other => panic!("expected UsbmuxdLinkFailed, got {other:?}"),
        }
    }

    #[test]
    fn a_plain_staging_name_is_required() {
        let link = ReplayLink::from_frame_log(FRAME_LOG).expect("the frame log parses");
        let mut installer = NativeInstaller::new(link, 2, 49152, 49153);
        let err = installer
            .install(IPA_BYTES, "../escape.ipa")
            .expect_err("the path-y name refuses");
        assert!(matches!(err, DeviceError::InstallProxyFailed { .. }));
    }

    /// Silence the unused-constant lint when the generator constants
    /// ride only the recording (the ops and header length are the
    /// fixture contract).
    #[test]
    fn the_fixture_ops_are_the_documented_ones() {
        assert_eq!(AFC_OP_STATUS, 0x01);
        assert_eq!(AFC_OP_FILE_OPEN, 0x0D);
        assert_eq!(AFC_OP_WRITE, 0x10);
        assert_eq!(AFC_OP_FILE_CLOSE, 0x14);
    }
}
