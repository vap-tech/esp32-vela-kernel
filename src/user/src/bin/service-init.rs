#![no_std]
#![no_main]

use vela_abi::syscall::{self as abi, SpawnCap, SpawnCaps};
use vela_user::{Buffer, file, sys};

vela_user::entry!(main);

const CONFIGS: [&[u8]; 2] = [b"/sd/etc/service", b"/sd/etc/service2"];
const RETRY_TICKS: u32 = 100;

fn run(vfs: u32, spawn: u32, path: &[u8], arg: &[u8], reply: &mut Buffer) -> Result<(), ()> {
    let (mut image, len) =
        file::fs_load_arena(vfs, path, abi::SPAWN_IMAGE_MAX, reply).map_err(|_| ())?;
    let mut caps = SpawnCaps::EMPTY;
    caps.count = 1;
    caps.caps[0] = SpawnCap {
        handle: vfs,
        rights: if vela_user::mount::is_valid_dynamic_prefix(arg)
            && arg.len() <= vela_user::mount::MAX_PREFIX
            && !arg.ends_with(b"/")
        {
            abi::CAP_SEND | abi::CAP_MOUNT_SCOPED
        } else {
            abi::CAP_SEND
        },
    };
    let (pid, _) = sys::call6(
        abi::SPAWN_IMAGE_WAIT,
        spawn,
        image.base() as u32,
        len as u32,
        arg.as_ptr() as u32,
        arg.len() as u32,
        &caps as *const SpawnCaps as u32,
    );
    let _ = image.release();
    if (pid as i32) < 0 {
        reply.clear();
        reply.push(0);
        reply.append(b"spawn errno ");
        reply.decimal(pid.wrapping_neg());
        return Err(());
    }
    Ok(())
}

fn main(vfs: u32, spawn: u32, slot: u32, _: u32, _: u32, _: u32) -> ! {
    let Some(&config_path) = CONFIGS.get(slot as usize) else {
        sys::process_exit();
    };
    let mut config = [0; 257];
    let mut reply = Buffer::new();
    let mut reported = false;
    loop {
        match file::fs_read_bulk(vfs, config_path, 0, &mut config, &mut reply) {
            Ok(n) => match vela_user::boot_cfg::parse_service_config(&config[..n]) {
                Ok(Some((path, arg))) => {
                    if run(vfs, spawn, path, arg, &mut reply).is_ok() {
                        sys::write(b"[service-init] service exited, restarting\n");
                        reported = false;
                    } else if !reported {
                        sys::write(b"[service-init] cannot start service: ");
                        sys::write(
                            reply
                                .as_slice()
                                .get(1..)
                                .unwrap_or_default()
                                .trim_ascii_end(),
                        );
                        sys::write(b"\n");
                        reported = true;
                    }
                }
                Ok(None) => reported = false,
                Err(()) if !reported => {
                    sys::write(b"[service-init] invalid /sd/etc/service\n");
                    reported = true;
                }
                Err(()) => {}
            },
            Err(_) => reported = false,
        }
        sys::sleep_ticks(RETRY_TICKS);
    }
}
