//! Exclusive Tab5 PCM playback. The kernel copies samples before submitting DMA.
use crate::{Error, Result};
use vela_abi::syscall as abi;
use vela_user::sys;

struct Stream;

impl Drop for Stream {
    fn drop(&mut self) {
        sys::call(abi::AUDIO_STREAM, abi::AUDIO_CLOSE, 0, 0, 0);
    }
}

/// Play signed little-endian 16-bit mono PCM sampled at 16 kHz and wait for drain.
/// This call blocks the caller. Other processes remain runnable while DMA plays.
pub fn play_pcm16(pcm: &[u8]) -> Result<()> {
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
        return Err(Error::InvalidArgument);
    }
    let status = sys::call(abi::AUDIO_STREAM, abi::AUDIO_OPEN, 0, 0, 0);
    if status != 0 {
        return Err(Error::Kernel(status));
    }
    let _stream = Stream;
    let mut blocks = pcm.chunks(abi::AUDIO_PCM_BYTES).peekable();
    while let Some(block) = blocks.next() {
        let last = u32::from(blocks.peek().is_none());
        loop {
            let status = sys::call(
                abi::AUDIO_STREAM,
                abi::AUDIO_PUSH,
                block.as_ptr() as u32,
                block.len() as u32,
                last,
            );
            match status {
                0 => break,
                abi::EAGAIN => sys::sleep_ticks(1),
                _ => return Err(Error::Kernel(status)),
            }
        }
    }
    loop {
        match sys::call(abi::AUDIO_STREAM, abi::AUDIO_POLL, 0, 0, 0) {
            0 => sys::sleep_ticks(1),
            1 => return Ok(()),
            status => return Err(Error::Kernel(status)),
        }
    }
}
