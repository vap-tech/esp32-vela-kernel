//! Unified userspace file-service IPC wire format shared by `sysd`, `ext4fs`,
//! dynamically mounted `/dev/*` drivers, and clients (`shell`, `cat`, `ls`, `init`).
//!
//! All requests carry a leading operation byte:
//! - `OP_READ`:      `[0, offset: u32 LE, path..]` -> `[STATUS_OK, bytes..]` (empty = EOF)
//! - `OP_LIST`:      `[1, cursor: u32 LE, path..]` -> `[STATUS_OK]` (EOF) or
//!                   `[STATUS_OK, next_cursor: u32 LE, end_of_name: u8, name_bytes..]`
//! - `OP_WRITE`:     `[2, offset: u32 LE, path_len: u8, path[..path_len], data..]` ->
//!                   `[STATUS_OK, optional_reply..]`
//! - `OP_STAT`:      `[3, path..]` -> `[STATUS_OK, size: u32 LE, kind: u8]`
//! - `OP_READ_BULK`: `[4, offset: u32 LE, max_len: u32 LE, path..]` via `IPC_CALL_BULK`
//!                   (`IPC_BULK_WRITE`) -> `[STATUS_OK, bytes_read: u32 LE]`
//! - `OP_MOUNT`:     `[5, prefix..]` via `IPC_CALL_CAP` attaching `(endpoint, CAP_SEND)`
//!                   (requires mount authority for the prefix) -> `[STATUS_OK]`
//! - `OP_UNMOUNT`:   `[6, prefix..]` via `IPC_CALL`
//!                   (requires mount authority for the prefix) -> `[STATUS_OK]`
//! - `OP_WRITE_BULK`: `[7, offset: u32 LE, len: u32 LE, path..]` via `IPC_CALL_BULK`
//!                   (`IPC_BULK_READ`) -> `[STATUS_OK, bytes_written: u32 LE]`
//! - `OP_UNLINK`:    `[8, path..]` via `IPC_CALL` -> `[STATUS_OK]` (file or empty dir)
//! - `OP_MKDIR`:     `[9, path..]` via `IPC_CALL` -> `[STATUS_OK]`
//! - `OP_WRITE_BULK_PROFILE`: `[12, offset: u32 LE, len: u32 LE, path..]`
//!                   same grant as OP_WRITE_BULK, explicit diagnostic reply.
//!
//! Any reply with `status != STATUS_OK` carries a human-readable diagnostic in `reply[1..]`.

use crate::syscall::IPC_BYTES;

pub const OP_READ: u8 = 0;
pub const OP_LIST: u8 = 1;
pub const OP_WRITE: u8 = 2;
pub const OP_STAT: u8 = 3;
pub const OP_READ_BULK: u8 = 4;
pub const OP_MOUNT: u8 = 5;
pub const OP_UNMOUNT: u8 = 6;
pub const OP_WRITE_BULK: u8 = 7;
pub const OP_UNLINK: u8 = 8;
pub const OP_MKDIR: u8 = 9;
/// Read-only experiment: same bulk transport as OP_READ_BULK, ext4 data reads
/// limited to single sectors. Explicit operation so older services reject it.
pub const OP_READ_BULK_SINGLE: u8 = 10;
/// Bulk-read control retaining the ext4 staging buffer and sector batching.
pub const OP_READ_BULK_STAGED: u8 = 11;

/// Explicit diagnostic write operation. Same request/grant as OP_WRITE_BULK.
/// Unsupported services must reject it rather than silently omit timings.
pub const OP_WRITE_BULK_PROFILE: u8 = 12;
/// [13, source_length, source_path.., destination_path..], no replacement.
pub const OP_RENAME: u8 = 13;
/// Same packet as OP_RENAME. Both files must exist; publish src at dst.
pub const OP_REPLACE: u8 = 14;

pub fn rename_paths_valid(src: &[u8], dst: &[u8]) -> bool {
    let valid = |path: &[u8]| {
        path.strip_prefix(b"/").is_some_and(|relative| {
            relative
                .split(|&b| b == b'/')
                .all(|part| !part.is_empty() && !matches!(part, b"." | b"..") && !part.contains(&0))
        })
    };
    src.len() <= IPC_BYTES - 2
        && dst.len() <= IPC_BYTES - 2 - src.len()
        && valid(src)
        && valid(dst)
        && src.rsplitn(2, |&b| b == b'/').nth(1) == dst.rsplitn(2, |&b| b == b'/').nth(1)
}

pub fn decode_rename(payload: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&len, paths) = payload.split_first()?;
    let (src, dst) = paths.split_at_checked(usize::from(len))?;
    rename_paths_valid(src, dst).then_some((src, dst))
}

/// Successful diagnostic reply contains four ext4 phase times, SD read/write
/// times, SD read/write call counts, and bulk-copy time. sysd appends forwarding
/// time. All times are elapsed 16 MHz ticks, including scheduling and nested IO.
/// Phases: path/create/truncate, allocation+zero, data writes, inode flush.
/// IO times are nested in those phases; forwarding encloses the service work.
pub const BULK_WRITE_SERVICE_PROFILE_BYTES: usize = 5 + 4 * 8 + 2 * 8 + 2 * 4 + 8;
pub const BULK_WRITE_PROFILE_BYTES: usize = BULK_WRITE_SERVICE_PROFILE_BYTES + 8;

/// Opt-in profiling for bulk-read operations. The request layout is unchanged;
/// ext4 replies append service timings and sysd appends forwarding time.
pub const BULK_READ_PROFILE: u8 = 0x80;

/// Recognize only read operations with the optional profiling bit.
/// Mutation and namespace operations cannot acquire this flag implicitly.
pub const fn bulk_read_operation(operation: u8) -> Option<u8> {
    let base = operation & !BULK_READ_PROFILE;
    match base {
        OP_READ_BULK | OP_READ_BULK_SINGLE | OP_READ_BULK_STAGED => Some(base),
        _ => None,
    }
}

/// Reply status codes.
pub const STATUS_OK: u8 = 0;
pub const STATUS_NOENT: u8 = 1;
pub const STATUS_ERR: u8 = 2;
/// Diagnostic accompanying STATUS_ERR when sysd cannot reach a mounted endpoint.
pub const MOUNT_UNAVAILABLE: &[u8] = b"sysd: mount unavailable\n";

/// Entry kinds returned by `OP_STAT`.
pub const KIND_FILE: u8 = 1;
pub const KIND_DIR: u8 = 2;

/// Header bytes for `OP_LIST` replies: `[status: u8, next: u32 LE, end_of_name: u8]`.
pub const DIR_HEADER: usize = 6;

/// Header bytes for `OP_READ` / `OP_LIST` requests: `[op: u8, pos: u32 LE]`.
pub const REQ_HEADER: usize = 5;

/// Header bytes for `OP_WRITE` requests: `[op: u8, offset: u32 LE, path_len: u8]`.
pub const WRITE_HEADER: usize = 6;

/// Header bytes for `OP_STAT` requests: `[op: u8]`.
pub const STAT_HEADER: usize = 1;

/// Byte length of a successful `OP_STAT` reply: `[status: u8, size: u32 LE, kind: u8]`.
pub const STAT_REPLY_BYTES: usize = 6;

/// Header bytes for `OP_READ_BULK` requests: `[op: u8, offset: u32 LE, max_len: u32 LE]`.
pub const BULK_READ_HEADER: usize = 9;

/// Byte length of a successful `OP_READ_BULK` reply: `[status: u8, bytes_read: u32 LE]`.
pub const BULK_READ_REPLY_BYTES: usize = 5;

/// Optional ext4 profiling suffix adds read/open and bulk-write elapsed u64
/// SYSTIMER ticks (16 MHz). sysd appends its forwarding elapsed ticks.
/// These are nested wall times and must not be summed across layers.
pub const BULK_READ_SERVICE_PROFILE_BYTES: usize = BULK_READ_REPLY_BYTES + 16;
pub const BULK_READ_PROFILE_BYTES: usize = BULK_READ_SERVICE_PROFILE_BYTES + 8;

/// Header bytes for `OP_WRITE_BULK` requests: `[op: u8, offset: u32 LE, len: u32 LE]`.
pub const BULK_WRITE_HEADER: usize = 9;

/// Byte length of a successful `OP_WRITE_BULK` reply: `[status: u8, bytes_written: u32 LE]`.
pub const BULK_WRITE_REPLY_BYTES: usize = 5;

/// Parsed diagnostic write response; counters are per request, never global.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteTimings {
    pub phases: [u64; 4],
    pub sd_ticks: [u64; 2],
    pub sd_calls: [u32; 2],
    pub copy_ticks: u64,
    pub forward_ticks: u64,
}

impl WriteTimings {
    pub fn decode(reply: &[u8]) -> Option<Self> {
        if reply.len() != BULK_WRITE_PROFILE_BYTES || reply[0] != STATUS_OK {
            return None;
        }
        let wide = |at| u64::from_le_bytes(reply[at..at + 8].try_into().unwrap());
        let word = |at| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap());
        Some(Self {
            phases: [wide(5), wide(13), wide(21), wide(29)],
            sd_ticks: [wide(37), wide(45)],
            sd_calls: [word(53), word(57)],
            copy_ticks: wide(61),
            forward_ticks: wide(69),
        })
    }
    pub fn accumulate(&mut self, other: Self) {
        for (a, b) in self.phases.iter_mut().zip(other.phases) {
            *a += b;
        }
        for (a, b) in self.sd_ticks.iter_mut().zip(other.sd_ticks) {
            *a += b;
        }
        for (a, b) in self.sd_calls.iter_mut().zip(other.sd_calls) {
            *a += b;
        }
        self.copy_ticks += other.copy_ticks;
        self.forward_ticks += other.forward_ticks;
    }
}

/// Header bytes for `OP_MOUNT` / `OP_UNMOUNT` requests: `[op: u8]`.
pub const MOUNT_HEADER: usize = 1;

/// Maximum path bytes accepted in `OP_READ` and `OP_LIST` requests.
pub const MAX_PATH: usize = IPC_BYTES - REQ_HEADER;

/// Maximum path bytes accepted in `OP_READ_BULK` requests.
pub const MAX_BULK_PATH: usize = IPC_BYTES - BULK_READ_HEADER;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_wire_checks_both_paths_and_length() {
        assert_eq!(
            decode_rename(b"\x05/sd/a/sd/b"),
            Some((b"/sd/a".as_slice(), b"/sd/b".as_slice()))
        );
        for bad in [
            b"".as_slice(),
            b"\xff/a/b",
            b"\x02/a",
            b"\x02/a/../b",
            b"\x05/sd/a/x/b",
            b"\x02/a/\0",
        ] {
            assert_eq!(decode_rename(bad), None);
        }
        let mut src = [b'a'; IPC_BYTES - 4];
        src[0] = b'/';
        assert!(rename_paths_valid(&src, b"/b"));
        assert!(!rename_paths_valid(&src, b"/bb"));
    }

    #[test]
    fn write_profile_requires_exact_successful_layout() {
        let mut reply = [0; BULK_WRITE_PROFILE_BYTES];
        assert!(BULK_WRITE_PROFILE_BYTES <= IPC_BYTES);
        for (at, value) in [
            (5, 11u64),
            (13, 12),
            (21, 13),
            (29, 14),
            (37, 15),
            (45, 16),
            (61, 17),
            (69, 18),
        ] {
            reply[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        reply[53..57].copy_from_slice(&19u32.to_le_bytes());
        reply[57..61].copy_from_slice(&20u32.to_le_bytes());
        let result = WriteTimings::decode(&reply).unwrap();
        assert_eq!(result.phases, [11, 12, 13, 14]);
        assert_eq!(result.sd_ticks, [15, 16]);
        assert_eq!(result.sd_calls, [19, 20]);
        assert_eq!(result.copy_ticks, 17);
        assert_eq!(result.forward_ticks, 18);
        let mut sum = result;
        sum.accumulate(result);
        assert_eq!(sum.phases, [22, 24, 26, 28]);
        assert_eq!(sum.sd_calls, [38, 40]);
        assert_eq!(sum.copy_ticks, 34);
        assert_eq!(sum.forward_ticks, 36);
        for len in 0..BULK_WRITE_PROFILE_BYTES {
            assert_eq!(WriteTimings::decode(&reply[..len]), None);
        }
        assert_eq!(
            WriteTimings::decode(&[0; BULK_WRITE_PROFILE_BYTES + 1]),
            None
        );
        reply[0] = STATUS_ERR;
        assert_eq!(WriteTimings::decode(&reply), None);
        assert_eq!(bulk_read_operation(OP_WRITE_BULK_PROFILE), None);
        assert_eq!(
            bulk_read_operation(OP_WRITE_BULK_PROFILE | BULK_READ_PROFILE),
            None
        );
    }

    #[test]
    fn profiling_flag_only_normalizes_bulk_reads() {
        for operation in [OP_READ_BULK, OP_READ_BULK_SINGLE, OP_READ_BULK_STAGED] {
            assert_eq!(bulk_read_operation(operation), Some(operation));
            assert_eq!(
                bulk_read_operation(operation | BULK_READ_PROFILE),
                Some(operation)
            );
        }
        for operation in [
            OP_READ,
            OP_LIST,
            OP_WRITE,
            OP_STAT,
            OP_MOUNT,
            OP_UNMOUNT,
            OP_WRITE_BULK,
            OP_UNLINK,
            OP_MKDIR,
            12,
            127,
        ] {
            assert_eq!(bulk_read_operation(operation), None);
            assert_eq!(bulk_read_operation(operation | BULK_READ_PROFILE), None);
        }
    }
}
