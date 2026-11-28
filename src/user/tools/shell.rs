#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]
#![cfg_attr(test, allow(dead_code, unused_imports))]

use vela_abi::{
    fs::WriteTimings,
    syscall::{self as abi, SpawnCap, SpawnCaps},
};
use vela_user::{
    Buffer, TextBuf,
    arena::Arena,
    file::{
        STATUS_NOENT, fs_load_arena, fs_mkdir, fs_unlink, fs_unmount, fs_write, fs_write_bulk,
        fs_write_bulk_profiled,
    },
    io, sys,
    term::EscapeFilter,
};

#[cfg(not(test))]
vela_user::entry!(main);

/// Bold green; the trailing space stays inside the colour so `vela:/$ ` is still a plain substring.
const PROMPT: &[u8] = b"\x1b[1;32mvela:/$ \x1b[0m";

const REDIR_BYTES: usize = 64 * 1024;

/// SRAM fallback under PSRAM pressure, never placed on the stack.
static mut REDIR_BUF: [u8; 2048] = [0; 2048];

#[derive(Clone, Copy)]
struct Caps {
    vfs: u32,
    input: u32,
    spawn: u32,
    display: u32,
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn spawn_program(
    caps: Caps,
    path: &[u8],
    argument: &[u8],
    stdin_handle: u32,
    stdout_handle: u32,
    implicit_cmd: bool,
    background_driver: bool,
    wait: bool,
) -> Option<u32> {
    if argument.len() > abi::SPAWN_ARG_MAX {
        sys::write(b"run: argument too long\n");
        return None;
    }
    let mut response = Buffer::new();
    let (mut arena, len) = match fs_load_arena(caps.vfs, path, abi::SPAWN_IMAGE_MAX, &mut response)
    {
        Ok(loaded) => loaded,
        Err(status) => {
            if implicit_cmd && status == STATUS_NOENT {
                sys::write(b"\x1b[31munknown command (try help)\x1b[0m\n");
            } else if response.len() > 1 {
                sys::write(&response.as_slice()[1..]);
            }
            return None;
        }
    };
    // Uniform child capability layout:
    //   cap0 (a0) = vfs
    //   cap1 (a3) = stdin  (optional CAP_RECEIVE stream)
    //   cap2 (a4) = stdout (optional CAP_SEND stream; 0 = kernel console)
    //   cap3 (a5) = extra  (display CAP_CONTROL for sdexport.elf)
    let mut spawn_caps = SpawnCaps::EMPTY;
    spawn_caps.count = 4;
    spawn_caps.caps[0] = SpawnCap {
        handle: caps.vfs,
        rights: if background_driver {
            abi::CAP_SEND | abi::CAP_ADMIN
        } else {
            abi::CAP_SEND
        },
    };
    if stdin_handle != 0 {
        spawn_caps.caps[1] = SpawnCap {
            handle: stdin_handle,
            rights: abi::CAP_RECEIVE,
        };
    }
    if stdout_handle != 0 {
        spawn_caps.caps[2] = SpawnCap {
            handle: stdout_handle,
            rights: abi::CAP_SEND,
        };
    }
    if path == b"/sd/bin/sdexport.elf" && caps.display != 0 {
        spawn_caps.caps[3] = SpawnCap {
            handle: caps.display,
            rights: abi::CAP_CONTROL,
        };
    }
    let syscall_num = if wait {
        abi::SPAWN_IMAGE_WAIT
    } else {
        abi::SPAWN_IMAGE
    };
    let (pid, _) = sys::call6(
        syscall_num,
        caps.spawn,
        arena.base() as u32,
        len as u32,
        argument.as_ptr() as u32,
        argument.len() as u32,
        &raw const spawn_caps as u32,
    );
    let _ = arena.release();
    if (pid as i32) < 0 {
        sys::write(b"run: ELF rejected or process slots exhausted\n");
        None
    } else {
        if background_driver {
            let mut out = TextBuf::<64>::new();
            out.append(b"started pid=");
            out.decimal(pid);
            out.push(b'\n');
            sys::write(out.as_slice());
        }
        Some(pid)
    }
}

/// Assemble exact buffer-sized writes regardless of stream packet boundaries.
/// Only EOF may flush a short tail; an empty stream still truncates the file.
struct RedirectBuffer<'a> {
    bytes: &'a mut [u8],
    used: usize,
    wrote_any: bool,
}

impl<'a> RedirectBuffer<'a> {
    fn new(bytes: &'a mut [u8]) -> Self {
        assert!(!bytes.is_empty());
        Self {
            bytes,
            used: 0,
            wrote_any: false,
        }
    }
    fn push(&mut self, mut packet: &[u8], mut flush: impl FnMut(&[u8]) -> bool) -> bool {
        while !packet.is_empty() {
            let n = packet.len().min(self.bytes.len() - self.used);
            self.bytes[self.used..self.used + n].copy_from_slice(&packet[..n]);
            self.used += n;
            packet = &packet[n..];
            if self.used == self.bytes.len() {
                if !flush(self.bytes) {
                    return false;
                }
                self.wrote_any = true;
                self.used = 0;
            }
        }
        true
    }
    fn finish(&mut self, flush: impl FnOnce(&[u8]) -> bool) -> bool {
        if self.used > 0 || !self.wrote_any {
            flush(&self.bytes[..self.used])
        } else {
            true
        }
    }
}

#[derive(Default)]
struct RedirectProfile {
    enabled: bool,
    buffer_bytes: usize,
    file: WriteTimings,
    rpc_ticks: u64,
    receive_ticks: u64,
    requests: u32,
    messages: u32,
    bytes: u32,
}

impl RedirectProfile {
    fn flush(
        &mut self,
        vfs: u32,
        path: &[u8],
        offset: &mut u32,
        data: &[u8],
        response: &mut Buffer,
    ) -> bool {
        let Some(end) = offset.checked_add(data.len() as u32) else {
            sys::write(b"redirect: file too large\n");
            return false;
        };
        let at = if self.enabled {
            sys::monotonic_16m()
        } else {
            0
        };
        let result = if self.enabled {
            fs_write_bulk_profiled(vfs, path, *offset, data, response, &mut self.file)
        } else {
            fs_write_bulk(vfs, path, *offset, data, response)
        };
        if self.enabled {
            self.rpc_ticks += sys::monotonic_16m() - at;
            self.requests += 1;
        }
        match result {
            Ok(n) if n == data.len() => {
                self.bytes += n as u32;
                *offset = end;
                true
            }
            _ => {
                sys::write(b"redirect: write failed\n");
                false
            }
        }
    }
    fn report(&self, wall: u64, failed: bool) {
        fn value(label: &[u8], n: u64) {
            let mut out = TextBuf::<96>::new();
            out.append(label);
            out.decimal64(n as u32, (n >> 32) as u32);
            out.push(b'\n');
            sys::write(out.as_slice());
        }
        if failed {
            sys::write(b"[write profile incomplete]\n");
        }
        value(b"write buffer bytes ", self.buffer_bytes as u64);
        value(b"write bytes ", self.bytes as u64);
        value(b"write requests ", self.requests as u64);
        value(b"stream messages ", self.messages as u64);
        for (label, ticks) in [
            (b"drain_us ".as_slice(), wall),
            (b"receive_us ", self.receive_ticks),
            (b"rpc_us ", self.rpc_ticks),
            (b"forward_us ", self.file.forward_ticks),
            (b"prepare_us ", self.file.phases[0]),
            (b"allocate_zero_us ", self.file.phases[1]),
            (b"data_us ", self.file.phases[2]),
            (b"inode_us ", self.file.phases[3]),
            (b"sd_read_us ", self.file.sd_ticks[0]),
            (b"sd_write_us ", self.file.sd_ticks[1]),
            (b"bulk_copy_us ", self.file.copy_ticks),
        ] {
            value(label, ticks / 16);
        }
        value(b"sd_read_calls ", self.file.sd_calls[0] as u64);
        value(b"sd_write_calls ", self.file.sd_calls[1] as u64);
    }
}

#[inline(never)]
fn drain_stream_to_file(vfs: u32, pipe: u32, path: &[u8], profiled: bool) {
    let mut profile = RedirectProfile {
        enabled: profiled,
        ..RedirectProfile::default()
    };
    let started = if profiled { sys::monotonic_16m() } else { 0 };
    let mut arena = Arena::new_psram(REDIR_BYTES).ok();
    let buf = if let Some(arena) = arena.as_ref() {
        // SAFETY: a private live allocation of at least REDIR_BYTES. Shell is
        // single-threaded; only synchronous read-only bulk grants expose it.
        // All grants end before the allocation is released below.
        unsafe { core::slice::from_raw_parts_mut(arena.base() as *mut u8, REDIR_BYTES) }
    } else {
        sys::write(b"redirect: PSRAM unavailable, using 2 KiB buffer\n");
        // SAFETY: single-threaded shell never re-enters this function.
        unsafe { &mut *core::ptr::addr_of_mut!(REDIR_BUF) }
    };
    profile.buffer_bytes = buf.len();
    let mut packed = RedirectBuffer::new(buf);
    let mut offset = 0u32;
    let mut response = Buffer::new();
    let mut write_failed = false;
    let mut chunk = [0u8; abi::IPC_BYTES];

    loop {
        let recv_at = if profiled { sys::monotonic_16m() } else { 0 };
        let (res, _) = sys::call6(
            abi::RECV,
            pipe,
            chunk.as_mut_ptr() as u32,
            chunk.len() as u32,
            0,
            0,
            0,
        );
        if profiled {
            profile.receive_ticks += sys::monotonic_16m() - recv_at;
        }
        if res == 0 {
            break;
        }
        if (res as i32) < 0 || res as usize > chunk.len() {
            sys::write(b"redirect: stream read failed\n");
            write_failed = true;
            break;
        }
        profile.messages += 1;
        let n = res as usize;
        if write_failed {
            continue;
        }
        write_failed = !packed.push(&chunk[..n], |data| {
            profile.flush(vfs, path, &mut offset, data, &mut response)
        });
    }

    if !write_failed {
        write_failed =
            !packed.finish(|data| profile.flush(vfs, path, &mut offset, data, &mut response));
    }
    // Drop the only mutable view before freeing memory. Every file RPC has
    // already replied, so no service can retain a live delegated grant.
    drop(packed);
    if let Some(arena) = arena.as_mut() {
        let _ = arena.release();
    }
    if profiled {
        profile.report(sys::monotonic_16m() - started, write_failed);
    }
}

#[inline(never)]
fn echo_to_file(text: &[u8], path: &[u8], vfs: u32) {
    let mut payload = Buffer::new();
    payload.append(text);
    payload.push(b'\n');
    let mut response = Buffer::new();
    if let Ok(len) = fs_write(vfs, path, 0, payload.as_slice(), &mut response)
        && len > 0
    {
        sys::write(&response.as_slice()[1..]);
    }
}

#[inline(never)]
fn echo_to_pipe(text: &[u8], pipe: u32) -> bool {
    let mut payload = Buffer::new();
    payload.append(text);
    payload.push(b'\n');
    if io::send_stream(pipe, payload.as_slice()).is_err() {
        return false;
    }
    // Send explicit 0-byte EOF frame so the consumer terminates cleanly.
    sys::call(abi::SEND, pipe, payload.ptr() as u32, 0, 0) == 0
}

/// Resident escape hatch: the external sdexport ELF cannot be loaded from a
/// quarantined filesystem. Repair itself remains an explicit host operation.
fn recover_sd(display: u32) {
    sys::write(b"USB-C writable recovery export. Unmount and eject on host.\n");
    if sys::call(abi::SD_EXPORT, display, abi::SD_EXPORT_START_RW, 0, 0) != 0 {
        sys::write(b"sdrecover: export unavailable\n");
        return;
    }
    loop {
        match sys::call(abi::SD_EXPORT, display, abi::SD_EXPORT_POLL, 0, 0) {
            0 => sys::sleep_ticks(1),
            1 => {
                sys::call(abi::YIELD, 0, 0, 0, 0);
            }
            abi::SD_EXPORT_EJECTED => break,
            _ => {
                sys::write(b"sdrecover: transport error\n");
                break;
            }
        }
    }
}

#[inline(never)]
fn rm_command(path: &[u8], vfs: u32) {
    if !path.starts_with(b"/") {
        sys::write(b"usage: rm </path>\n");
        return;
    }
    let mut response = Buffer::new();
    if fs_unlink(vfs, path, &mut response).is_err() && response.len() > 1 {
        sys::write(&response.as_slice()[1..]);
    }
}

#[inline(never)]
fn mkdir_command(path: &[u8], vfs: u32) {
    if !path.starts_with(b"/") {
        sys::write(b"usage: mkdir </path>\n");
        return;
    }
    let mut response = Buffer::new();
    if fs_mkdir(vfs, path, &mut response).is_err() && response.len() > 1 {
        sys::write(&response.as_slice()[1..]);
    }
}

#[inline(never)]
fn umount_command(prefix: &[u8], vfs: u32) {
    if !prefix.starts_with(b"/") {
        sys::write(b"usage: umount </mount/prefix>\n");
        return;
    }
    let mut response = Buffer::new();
    if fs_unmount(vfs, prefix, &mut response).is_err() && response.len() > 1 {
        sys::write(&response.as_slice()[1..]);
    }
}

fn is_tool_name(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Resolve a command stage into `(elf_path, arg, implicit_cmd, pass_interactive_stdin)`.
fn resolve_external<'a>(
    stage: &'a [u8],
    path_buf: &'a mut Buffer,
) -> Option<(&'a [u8], &'a [u8], bool, bool)> {
    let mut words = stage.splitn(2, |&b| b == b' ');
    let cmd = words.next().unwrap_or_default();
    let arg = words.next().unwrap_or_default().trim_ascii();
    if cmd == b"run" {
        let mut parts = arg.splitn(2, |&b| b == b' ');
        let path = parts.next().unwrap_or_default();
        let prog_arg = parts.next().unwrap_or_default().trim_ascii();
        if path.starts_with(b"/") {
            Some((path, prog_arg, false, true))
        } else {
            sys::write(b"usage: run </path/to/app.elf> [arg]\n");
            None
        }
    } else if is_tool_name(cmd) {
        path_buf.clear();
        path_buf.append(b"/sd/bin/");
        path_buf.append(cmd);
        path_buf.append(b".elf");
        Some((path_buf.as_slice(), arg, true, false))
    } else {
        sys::write(b"\x1b[31munknown command (try help)\x1b[0m\n");
        None
    }
}

#[inline(never)]
fn run_pipeline(left: &[u8], right: &[u8], out_path: Option<&[u8]>, caps: Caps, profiled: bool) {
    let Ok(mid_pipe) = sys::endpoint_create_stream() else {
        sys::write(b"pipe: endpoint table full\n");
        return;
    };
    let out_pipe = if out_path.is_some() {
        match sys::endpoint_create_stream() {
            Ok(ep) => ep,
            Err(_) => {
                let _ = sys::endpoint_close(mid_pipe);
                sys::write(b"redirect: endpoint table full\n");
                return;
            }
        }
    } else {
        0
    };

    // Start left stage (either `echo` builtin or external ELF writing to `mid_pipe`).
    let mut left_words = left.splitn(2, |&b| b == b' ');
    let left_cmd = left_words.next().unwrap_or_default();
    let left_arg = left_words.next().unwrap_or_default().trim_ascii();
    let left_ok = if left_cmd == b"echo" {
        echo_to_pipe(left_arg, mid_pipe)
    } else {
        let mut path_buf = Buffer::new();
        if let Some((path, arg, implicit, _)) = resolve_external(left, &mut path_buf) {
            spawn_program(caps, path, arg, 0, mid_pipe, implicit, false, false).is_some()
        } else {
            false
        }
    };

    if left_ok {
        let mut path_buf = Buffer::new();
        if let Some((path, arg, implicit, _)) = resolve_external(right, &mut path_buf) {
            let wait_right = out_pipe == 0;
            if spawn_program(
                caps, path, arg, mid_pipe, out_pipe, implicit, false, wait_right,
            )
            .is_some()
                && let Some(dest) = out_path
            {
                drain_stream_to_file(caps.vfs, out_pipe, dest, profiled);
            }
        }
    }

    if out_pipe != 0 {
        let _ = sys::endpoint_close(out_pipe);
    }
    let _ = sys::endpoint_close(mid_pipe);
}

#[inline(never)]
fn run_single(stage: &[u8], out_path: Option<&[u8]>, caps: Caps, profiled: bool) {
    let mut words = stage.splitn(2, |&b| b == b' ');
    let cmd = words.next().unwrap_or_default();
    let arg = words.next().unwrap_or_default().trim_ascii();

    match cmd {
        b"help" => {
            sys::write(
                b"\x1b[96mhelp\x1b[0m | \x1b[96mls\x1b[0m [path] | \x1b[96mcat\x1b[0m [path] | \x1b[96mwc\x1b[0m [path] | \x1b[96mecho\x1b[0m <val> | \x1b[96mmkdir\x1b[0m <path> | \x1b[96mrm\x1b[0m <path>\n\x1b[96mrun\x1b[0m <elf> [arg] | \x1b[96mstart\x1b[0m <drv.elf> [arg] | \x1b[96mumount\x1b[0m <path> | \x1b[96msdexport\x1b[0m [s|rw] | \x1b[96mexit\x1b[0m\nRecovery: sdrecover (resident writable USB export)\nProfiling: profilewrite <cmd> > </sd/path>\nStreams: <cmd1> | <cmd2> [> <path>]   <cmd> > <path>   (writable /sd, /dev, /mnt)\n",
            );
        }
        b"echo" => {
            if let Some(path) = out_path {
                echo_to_file(arg, path, caps.vfs);
            } else {
                sys::write(arg);
                sys::write(b"\n");
            }
        }
        b"sdrecover" if arg.is_empty() && out_path.is_none() => recover_sd(caps.display),
        b"sdrecover" => sys::write(b"usage: sdrecover (host repair, then eject)\n"),
        b"rm" => rm_command(arg, caps.vfs),
        b"mkdir" => mkdir_command(arg, caps.vfs),
        b"umount" => umount_command(arg, caps.vfs),
        b"exit" => sys::process_exit(),
        b"start" => {
            let mut parts = arg.splitn(2, |&b| b == b' ');
            let path = parts.next().unwrap_or_default();
            let prog_arg = parts.next().unwrap_or_default().trim_ascii();
            if path.starts_with(b"/") {
                let _ = spawn_program(caps, path, prog_arg, 0, 0, false, true, false);
            } else {
                sys::write(b"usage: start </path/to/driver.elf> [arg]\n");
            }
        }
        _ => {
            let mut path_buf = Buffer::new();
            let Some((path, prog_arg, implicit, interactive)) =
                resolve_external(stage, &mut path_buf)
            else {
                return;
            };
            if let Some(dest) = out_path {
                let Ok(out_pipe) = sys::endpoint_create_stream() else {
                    sys::write(b"redirect: endpoint table full\n");
                    return;
                };
                if spawn_program(caps, path, prog_arg, 0, out_pipe, implicit, false, false)
                    .is_some()
                {
                    drain_stream_to_file(caps.vfs, out_pipe, dest, profiled);
                }
                let _ = sys::endpoint_close(out_pipe);
            } else {
                let stdin = if interactive { caps.input } else { 0 };
                let _ = spawn_program(caps, path, prog_arg, stdin, 0, implicit, false, true);
            }
        }
    }
}

fn command(line: &Buffer, caps: Caps) {
    let text = line.as_slice().trim_ascii();
    let (profiled, text) = match text.strip_prefix(b"profilewrite ") {
        Some(text) => (true, text.trim_ascii()),
        None => (false, text),
    };
    if text.is_empty() {
        return;
    }
    let (pipeline, out_path) = if let Some(pos) = text.iter().rposition(|&b| b == b'>') {
        let lhs = text[..pos].trim_ascii();
        let rhs = text[pos + 1..].trim_ascii();
        if lhs.is_empty() || !rhs.starts_with(b"/") {
            sys::write(b"usage: <cmd> > </path>\n");
            return;
        }
        (lhs, Some(rhs))
    } else {
        (text, None)
    };

    let first_command = pipeline.split(|&b| b == b' ').next().unwrap_or_default();
    if profiled
        && (out_path.is_none()
            || matches!(
                first_command,
                b"help"
                    | b"echo"
                    | b"rm"
                    | b"mkdir"
                    | b"umount"
                    | b"exit"
                    | b"start"
                    | b"sdrecover"
            ))
    {
        sys::write(b"usage: profilewrite <external cmd> > </path>\n");
        return;
    }
    if let Some(pos) = pipeline.iter().position(|&b| b == b'|') {
        let left = pipeline[..pos].trim_ascii();
        let right = pipeline[pos + 1..].trim_ascii();
        if left.is_empty() || right.is_empty() || right.contains(&b'|') {
            sys::write(b"usage: <cmd1> | <cmd2> [> </path>]\n");
            return;
        }
        run_pipeline(left, right, out_path, caps, profiled);
    } else {
        run_single(pipeline, out_path, caps, profiled);
    }
}

#[cfg(not(test))]
fn main(
    vfs_handle: u32,
    _arg: u32,
    _len: u32,
    input_handle: u32,
    spawn_cap: u32,
    display_cap: u32,
) -> ! {
    if vfs_handle == 0 || input_handle == 0 || spawn_cap == 0 {
        sys::write(b"shell: missing required capabilities\n");
        sys::process_exit();
    }
    let caps = Caps {
        vfs: vfs_handle,
        input: input_handle,
        spawn: spawn_cap,
        display: display_cap,
    };
    let mut line = Buffer::new();
    let mut skip_lf = false;
    let mut overflow = false;
    let mut escapes = EscapeFilter::new();
    sys::write(PROMPT);
    loop {
        let mut input = Buffer::new();
        if !input.receive(input_handle) {
            sys::process_exit();
        }
        for i in 0..input.len() {
            let byte = input.get(i);
            if escapes.swallow(byte) {
                continue;
            }
            if byte == b'\n' && skip_lf {
                skip_lf = false;
                continue;
            }
            skip_lf = byte == b'\r';
            if byte == b'\r' || byte == b'\n' {
                sys::write(b"\n");
                if overflow {
                    sys::write(b"line too long\n");
                } else {
                    command(&line, caps);
                }
                line.clear();
                overflow = false;
                sys::write(PROMPT);
            } else if byte == 8 || byte == 127 {
                if line.pop() {
                    sys::write(b"\x08 \x08");
                }
            } else if (32..127).contains(&byte) {
                if line.len() < 80 {
                    line.push(byte);
                    sys::write(core::slice::from_ref(&byte));
                } else {
                    overflow = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RedirectBuffer;

    #[test]
    fn redirect_preserves_packets_and_flushes_exact_buffers() {
        for capacity in [2048, 65536] {
            for len in [
                0usize, 1, 2047, 2048, 2049, 65535, 65536, 65537, 131072, 131084,
            ] {
                let input: Vec<u8> = (0..len).map(|i| (i * 37 + i / 251) as u8).collect();
                for packet_len in [1, 95, 96] {
                    let mut backing = vec![0xa5; capacity];
                    let mut buffer = RedirectBuffer::new(&mut backing);
                    let mut output = Vec::new();
                    let mut sizes = Vec::new();
                    let mut flush = |data: &[u8]| {
                        sizes.push(data.len());
                        output.extend_from_slice(data);
                        true
                    };
                    // cat restarts 96-byte messages at every 64-KiB read.
                    for read in input.chunks(65536) {
                        for packet in read.chunks(packet_len) {
                            assert!(buffer.push(packet, &mut flush));
                        }
                    }
                    assert!(buffer.finish(&mut flush));
                    assert_eq!(output, input);
                    assert_eq!(sizes.len(), len.div_ceil(capacity).max(1));
                    for size in &sizes[..sizes.len() - 1] {
                        assert_eq!(*size, capacity);
                    }
                    assert_eq!(
                        *sizes.last().unwrap(),
                        if len == 0 {
                            0
                        } else {
                            (len - 1) % capacity + 1
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn redirect_stops_on_full_or_tail_write_failure() {
        let mut backing = [0; 2048];
        let mut buffer = RedirectBuffer::new(&mut backing);
        let mut calls = 0;
        assert!(!buffer.push(&[0x5a; 8192], |data| {
            assert_eq!(data, &[0x5a; 2048]);
            calls += 1;
            calls < 2
        }));
        assert_eq!(calls, 2);
        let mut buffer = RedirectBuffer::new(&mut backing);
        assert!(buffer.push(b"tail", |_| panic!("premature flush")));
        assert!(!buffer.finish(|data| {
            assert_eq!(data, b"tail");
            false
        }));
        let mut buffer = RedirectBuffer::new(&mut backing);
        assert!(!buffer.finish(|data| {
            assert!(data.is_empty());
            false
        }));
    }
}
