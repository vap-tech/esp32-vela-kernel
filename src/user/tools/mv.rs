#![no_std]
#![no_main]

use vela_abi::syscall as abi;
use vela_user::{Buffer, file, io, sys};

vela_user::entry!(main);

fn main(vfs: u32, arg: u32, len: u32, stdin: u32, stdout: u32, _: u32) -> ! {
    io::init(stdin, stdout);
    if arg != 0 && len > 0 && len <= abi::SPAWN_ARG_MAX as u32 {
        // SAFETY: the loader copied these argument bytes to our private stack.
        let args = unsafe { core::slice::from_raw_parts(arg as *const u8, len as usize) };
        let mut words = args
            .split(u8::is_ascii_whitespace)
            .filter(|w| !w.is_empty());
        let first = words.next();
        let replace = first == Some(b"--replace");
        let src = if replace { words.next() } else { first };
        if let (Some(src), Some(dst), None) = (src, words.next(), words.next()) {
            let mut response = Buffer::new();
            let result = if replace {
                file::fs_replace(vfs, src, dst, &mut response)
            } else {
                file::fs_rename(vfs, src, dst, &mut response)
            };
            if result.is_err() {
                io::ewrite(response.as_slice().get(1..).unwrap_or(b"rename failed\n"));
            }
            io::close_stdout();
            sys::process_exit();
        }
    }
    io::ewrite(b"usage: mv [--replace] /directory/old /directory/new\n");
    io::close_stdout();
    sys::process_exit();
}
