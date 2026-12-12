//! Byte-level access to a device, abstracted so the protocol layer can be
//! tested against fixtures instead of hardware.

use std::ffi::CString;

use hidapi::{HidApi, HidDevice};

use crate::device::new_hid_api;
use crate::error::{Error, Result};

/// Raw HID report I/O used by [`crate::DeviceController`].
///
/// Buffers follow hidapi conventions: byte 0 is the report ID (0 for the
/// Lamzu command channel), so a 64-byte feature report is a 65-byte buffer.
pub trait Transport {
    /// Send a feature report (`data[0]` is the report ID).
    fn send_feature_report(&self, data: &[u8]) -> Result<()>;

    /// Read a feature report into `buf` (`buf[0]` holds the report ID to
    /// read). Returns the number of bytes written, including the report ID.
    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize>;

    /// Read an input report, waiting at most `timeout_ms` milliseconds
    /// (-1 blocks). Returns 0 when the timeout expires without a report.
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize>;
}

/// [`Transport`] over a hidapi device handle.
pub struct HidTransport {
    device: HidDevice,
    vendor_id: u16,
    product_id: u16,
    // Keep the hidapi context alive for as long as the device handle.
    _api: HidApi,
}

impl HidTransport {
    /// Open the HID interface at `path` (as listed by [`crate::list_devices`]).
    pub fn open(path: &str) -> Result<Self> {
        let api = new_hid_api()?;
        let c_path = CString::new(path)
            .map_err(|_| Error::InvalidArgument("device path contains a NUL byte".into()))?;
        let (vendor_id, product_id) = api
            .device_list()
            .find(|d| d.path() == c_path.as_c_str())
            .map(|d| (d.vendor_id(), d.product_id()))
            .unwrap_or_default();
        if vendor_id == crate::device_db::ATLANTIS_VID {
            return Err(Error::Unsupported(
                "the original Atlantis (VID 0x3554) uses a different 16-byte protocol",
            ));
        }
        let device = api.open_path(&c_path)?;
        Ok(Self {
            device,
            vendor_id,
            product_id,
            _api: api,
        })
    }

    /// USB vendor ID of the opened device (0 if it could not be determined).
    pub fn vendor_id(&self) -> u16 {
        self.vendor_id
    }

    /// USB product ID of the opened device (0 if it could not be determined).
    pub fn product_id(&self) -> u16 {
        self.product_id
    }
}

impl Transport for HidTransport {
    fn send_feature_report(&self, data: &[u8]) -> Result<()> {
        Ok(self.device.send_feature_report(data)?)
    }

    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize> {
        Ok(self.device.get_feature_report(buf)?)
    }

    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        Ok(self.device.read_timeout(buf, timeout_ms)?)
    }
}

/// Fixture transport for unit tests: answers commands from a table of
/// canned responses, optionally preceded by a queue of stale responses.
#[cfg(test)]
pub(crate) mod mock {
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, VecDeque};

    use super::Transport;
    use crate::error::Result;

    /// Key identifying a command: (device ID, category, opcode, first param).
    pub(crate) type Key = (u8, u8, u8, u8);

    /// How the mock reacts to write commands (opcode bit 7 clear).
    #[derive(Default, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Writes {
        /// Only canned responses (an unknown write reads back zeros).
        #[default]
        Canned,
        /// Acknowledge every write by echoing it with status 0xA1, but keep
        /// answering reads from the canned table (a device that ignores
        /// writes).
        Ignore,
        /// Acknowledge every write and make the matching read (same
        /// category, opcode | 0x80, same profile byte) return the written
        /// payload from then on, like a device that stores it.
        Store,
    }

    #[derive(Default)]
    pub(crate) struct MockTransport {
        responses: RefCell<HashMap<Key, Vec<u8>>>,
        /// Returned (in order) before consulting `responses`.
        queued: RefCell<VecDeque<Vec<u8>>>,
        last_command: RefCell<Vec<u8>>,
        writes: Writes,
        pub(crate) sends: Cell<usize>,
        pub(crate) reads: Cell<usize>,
        /// Commands that were sent, as (device, category, opcode, param).
        pub(crate) log: RefCell<Vec<Key>>,
        /// Full 65-byte buffers of every command sent.
        pub(crate) sent: RefCell<Vec<Vec<u8>>>,
    }

    impl MockTransport {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        /// Answer the command identified by `key` with `response`.
        pub(crate) fn on(self, key: Key, response: Vec<u8>) -> Self {
            self.responses.borrow_mut().insert(key, response);
            self
        }

        /// Choose how writes are handled (see [`Writes`]).
        pub(crate) fn writes(mut self, writes: Writes) -> Self {
            self.writes = writes;
            self
        }

        /// Full buffers of the write commands sent so far, in order.
        pub(crate) fn sent_writes(&self) -> Vec<Vec<u8>> {
            self.sent
                .borrow()
                .iter()
                .filter(|b| b[6] & 0x80 == 0)
                .cloned()
                .collect()
        }

        fn handle_write(&self, data: &[u8]) {
            let (device, category, opcode, param) = Self::key_of(data);
            if self.writes == Writes::Canned || opcode & 0x80 != 0 {
                return;
            }
            let mut echo = data.to_vec();
            echo.resize(65, 0);
            echo[1] = 0xA1;
            let mut responses = self.responses.borrow_mut();
            responses.insert((device, category, opcode, param), echo.clone());
            if self.writes == Writes::Store {
                echo[6] = opcode | 0x80;
                responses.insert((device, category, opcode | 0x80, param), echo);
            }
        }

        /// Return `response` for the next read, whatever was sent.
        pub(crate) fn queue(self, response: Vec<u8>) -> Self {
            self.queued.borrow_mut().push_back(response);
            self
        }

        fn key_of(buf: &[u8]) -> Key {
            // buf[0] is the report ID; the command follows.
            (buf[3], buf[5], buf[6], buf[7])
        }
    }

    impl Transport for MockTransport {
        fn send_feature_report(&self, data: &[u8]) -> Result<()> {
            self.sends.set(self.sends.get() + 1);
            self.log.borrow_mut().push(Self::key_of(data));
            self.sent.borrow_mut().push(data.to_vec());
            *self.last_command.borrow_mut() = data.to_vec();
            self.handle_write(data);
            Ok(())
        }

        fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize> {
            self.reads.set(self.reads.get() + 1);
            let response = match self.queued.borrow_mut().pop_front() {
                Some(r) => r,
                None => {
                    let key = Self::key_of(&self.last_command.borrow());
                    // Unknown commands read back an all-zero buffer, like a
                    // device whose response buffer is not ready.
                    self.responses
                        .borrow()
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| vec![0; 65])
                }
            };
            let len = response.len().min(buf.len());
            buf[..len].copy_from_slice(&response[..len]);
            Ok(len)
        }

        fn read_timeout(&self, _buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
            Ok(0)
        }
    }

    /// Build a standard-layout response as hidapi returns it:
    /// `[report ID, marker, 0, device, len, category, opcode, data...]`,
    /// zero-padded to 65 bytes.
    pub(crate) fn response(device: u8, category: u8, opcode: u8, data: &[u8]) -> Vec<u8> {
        let mut r = vec![0u8; 65];
        r[1] = 0xA1;
        r[3] = device;
        r[4] = data.len() as u8;
        r[5] = category;
        r[6] = opcode;
        r[7..7 + data.len()].copy_from_slice(data);
        r
    }
}
