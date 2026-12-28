//! The microphone: the default one of Windows, in shared mode, on a thread of its own (WASAPI; copied from Flare's
//! `mic.rs`). It is open only between [`open`] and the end of `stop`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use crate::wav::{self, RATE};

/// Where the sound comes from. `File` is a test's: a WAV played in real time, then silence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Default,
    File(PathBuf),
}

/// Why there is no sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// No microphone, or it went away.
    None,
    Denied,
    Other,
}

pub enum Heard {
    /// It is open.
    Open,
    Sound(Vec<f32>),
    /// Nothing more comes.
    Lost(Problem),
}

/// Hears until `stop` is set. The channel closes when the microphone is closed.
pub fn open(source: Source, stop: Arc<AtomicBool>, tx: Sender<Heard>) {
    let run = move || {
        let end = match source {
            Source::Default => real(&stop, &tx),
            Source::File(f) => file(&f, &stop, &tx),
        };
        if let Err(p) = end {
            let _ = tx.send(Heard::Lost(p));
        }
    };
    // No thread: the channel closes at once, which says that nothing came.
    let _ = std::thread::Builder::new().name("mic".into()).spawn(run);
}

fn file(path: &std::path::Path, stop: &AtomicBool, tx: &Sender<Heard>) -> Result<(), Problem> {
    // sync-ok: a test's microphone, on its own thread
    let bytes = std::fs::read(path).map_err(|_| Problem::None)?;
    let sound = wav::decode(&bytes).ok_or(Problem::Other)?;
    let _ = tx.send(Heard::Open);
    let part = RATE as usize / 20;
    let mut parts = sound.chunks(part);
    while !stop.load(Ordering::SeqCst) {
        let s = parts
            .next()
            .map_or_else(|| vec![0.0; part], <[f32]>::to_vec);
        let _ = tx.send(Heard::Sound(s));
        // sync-ok: a test's microphone, on its own thread
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(not(windows))]
fn real(_: &AtomicBool, _: &Sender<Heard>) -> Result<(), Problem> {
    Err(Problem::None)
}

#[cfg(windows)]
use wasapi::real;

#[cfg(windows)]
mod wasapi {
    use super::*;
    use crate::wav::Down;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AudioCategory_Communications, AudioClientProperties, IAudioCaptureClient, IAudioClient,
        IAudioClient2, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
        eCapture, eConsole,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    };
    use windows::core::Interface;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    fn problem(e: &windows::core::Error) -> Problem {
        const DENIED: u32 = 0x8007_0005;
        const NOT_FOUND: u32 = 0x8007_0490;
        const INVALIDATED: u32 = 0x8889_0004;
        const CREATE_FAILED: u32 = 0x8889_0008;
        match e.code().0 as u32 {
            DENIED => Problem::Denied,
            NOT_FOUND | INVALIDATED | CREATE_FAILED => Problem::None,
            _ => Problem::Other,
        }
    }

    #[derive(Clone, Copy)]
    enum Kind {
        F32,
        I16,
        I24,
        I32,
    }

    /// # Safety
    /// `f` points to a format Windows gave, with its extension when the tag says so.
    unsafe fn kind(f: *const WAVEFORMATEX) -> Option<Kind> {
        // SAFETY: as above; the reads need no alignment.
        let (tag, bits) = unsafe {
            let w = f.read_unaligned();
            let tag = match w.wFormatTag {
                0xFFFE => {
                    let more = f.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned();
                    more.SubFormat.data1
                }
                t => u32::from(t),
            };
            (tag, w.wBitsPerSample)
        };
        match (tag, bits) {
            (3, 32) => Some(Kind::F32),
            (1, 16) => Some(Kind::I16),
            (1, 24) => Some(Kind::I24),
            (1, 32) => Some(Kind::I32),
            _ => None,
        }
    }

    fn first_channel(data: &[u8], block: usize, kind: Kind) -> Vec<f32> {
        data.chunks_exact(block)
            .map(|b| match kind {
                Kind::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                Kind::I16 => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
                Kind::I24 => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
                Kind::I32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
            })
            .collect()
    }

    struct Event(HANDLE);

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: made by CreateEventW below and closed once.
            unsafe { CloseHandle(self.0.0) };
        }
    }

    pub fn real(stop: &AtomicBool, tx: &Sender<Heard>) -> Result<(), Problem> {
        let no = |e: windows::core::Error| problem(&e);
        // SAFETY: standard shared-mode capture on this thread, which owns every object made here; the format is read
        // before it is freed, and a buffer is read between its GetBuffer and ReleaseBuffer.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(no)?;
            let mic = all
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .map_err(no)?;
            let client: IAudioClient = mic.Activate(CLSCTX_ALL, None).map_err(no)?;
            // Windows then takes the echo and the noise away, as for a call.
            if let Ok(c) = client.cast::<IAudioClient2>() {
                let _ = c.SetClientProperties(&AudioClientProperties {
                    cbSize: size_of::<AudioClientProperties>() as u32,
                    eCategory: AudioCategory_Communications,
                    ..Default::default()
                });
            }
            let format = client.GetMixFormat().map_err(no)?;
            let (f, kind) = (format.read_unaligned(), kind(format));
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
            let made =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, format, None);
            CoTaskMemFree(Some(format.cast()));
            made.map_err(no)?;
            let kind = kind.ok_or(Problem::Other)?;
            let block = usize::from(f.nBlockAlign);
            if block < usize::from(f.wBitsPerSample / 8) || block == 0 {
                return Err(Problem::Other);
            }
            let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            if event.is_null() {
                return Err(Problem::Other);
            }
            let event = Event(HANDLE(event));
            client.SetEventHandle(event.0).map_err(no)?;
            let capture: IAudioCaptureClient = client.GetService().map_err(no)?;
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            client.Start().map_err(no)?;
            let _ = tx.send(Heard::Open);
            let mut down = Down::from(f.nSamplesPerSec);
            let end = loop {
                if stop.load(Ordering::SeqCst) {
                    break Ok(());
                }
                match capture.GetNextPacketSize() {
                    Ok(0) => {
                        WaitForSingleObject(event.0.0, 50);
                        continue;
                    }
                    Ok(_) => {}
                    Err(e) => break Err(problem(&e)),
                }
                let (mut data, mut n, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                if let Err(e) = capture.GetBuffer(&mut data, &mut n, &mut flags, None, None) {
                    break Err(problem(&e));
                }
                let n_all = n as usize;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let sound = if silent || data.is_null() {
                    vec![0.0; n_all]
                } else {
                    first_channel(std::slice::from_raw_parts(data, n_all * block), block, kind)
                };
                let _ = capture.ReleaseBuffer(n);
                let _ = tx.send(Heard::Sound(down.take(&sound)));
            };
            let _ = client.Stop();
            end
        }
    }
}
