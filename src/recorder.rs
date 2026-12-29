//! Microphone capture via winmm `waveIn`: 16 kHz mono 16-bit — exactly what
//! TinyASR wants. Buffers are recycled through MM_WIM_DATA messages posted to
//! the hidden main window (CALLBACK_WINDOW).
//!
//! IMPORTANT: WAVEHDR structs are owned by the driver until unprepared, so
//! they (and their sample buffers) must live at stable heap addresses —
//! allocated before being prepared and never moved.

use std::sync::mpsc::{Receiver, Sender};

use windows::core::PSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Media::Audio::{
    waveInAddBuffer, waveInClose, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart,
    waveInStop, waveInUnprepareHeader, HWAVEIN, MIDI_WAVE_OPEN_TYPE, WAVEFORMATEX, WAVEHDR,
};

pub const MM_WIM_DATA: u32 = 0x3C0;
pub const CALLBACK_WINDOW: u32 = 0x4;
pub const WAVE_MAPPER: u32 = u32::MAX;

const N_BUFFERS: usize = 4;
const SAMPLES_PER_BUF: usize = 1600; // 100 ms @ 16 kHz

pub struct Recorder {
    hin: HWAVEIN,
    hdrs: Vec<WAVEHDR>,
    bufs: Vec<Vec<i16>>,
    tx: Sender<Vec<f32>>,
    active: bool,
}

impl Recorder {
    /// Open the default recording device and stream PCM f32 chunks
    /// (16 kHz mono, in [-1, 1]) into the returned channel.
    pub fn start(hwnd: HWND) -> Option<(Recorder, Receiver<Vec<f32>>)> {
        let (tx, rx) = std::sync::mpsc::channel();
        unsafe {
            let fmt = WAVEFORMATEX {
                wFormatTag: 1, // WAVE_FORMAT_PCM
                nChannels: 1,
                nSamplesPerSec: 16_000,
                nAvgBytesPerSec: 32_000,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let mut hin = HWAVEIN::default();
            let r = waveInOpen(
                Some(&mut hin),
                WAVE_MAPPER,
                &fmt,
                hwnd.0 as usize,
                0,
                MIDI_WAVE_OPEN_TYPE(CALLBACK_WINDOW),
            );
            if r != 0 {
                return None;
            }
            let mut rec = Recorder {
                hin,
                hdrs: Vec::new(),
                bufs: Vec::new(),
                tx,
                active: true,
            };
            // allocate everything first — no reallocation after this point
            for _ in 0..N_BUFFERS {
                rec.bufs.push(vec![0i16; SAMPLES_PER_BUF]);
                rec.hdrs.push(WAVEHDR {
                    lpData: PSTR(std::ptr::null_mut()),
                    dwBufferLength: (SAMPLES_PER_BUF * 2) as u32,
                    dwBytesRecorded: 0,
                    dwUser: 0,
                    dwFlags: 0,
                    dwLoops: 0,
                    lpNext: std::ptr::null_mut(),
                    reserved: 0,
                });
            }
            for i in 0..N_BUFFERS {
                let hdr: *mut WAVEHDR = &mut rec.hdrs[i];
                let data: *mut i16 = rec.bufs[i].as_mut_ptr();
                (*hdr).lpData = PSTR(data as *mut u8);
                let cbsize = std::mem::size_of::<WAVEHDR>() as u32;
                if waveInPrepareHeader(hin, hdr, cbsize) != 0
                    || waveInAddBuffer(hin, hdr, cbsize) != 0
                {
                    rec.stop();
                    return None;
                }
            }
            if waveInStart(hin) != 0 {
                rec.stop();
                return None;
            }
            Some((rec, rx))
        }
    }

    /// Called from the main window proc on MM_WIM_DATA.
    pub fn on_data(&mut self, hdr: *mut WAVEHDR) {
        unsafe {
            if !self.active || hdr.is_null() {
                return;
            }
            let h = &mut *hdr;
            let n = (h.dwBytesRecorded / 2) as usize;
            // WAVEHDR is packed — copy the field out before taking a pointer
            let data = h.lpData;
            if n > 0 {
                let ptr = data.as_ptr() as *const i16;
                let samples: Vec<f32> = std::slice::from_raw_parts(ptr, n)
                    .iter()
                    .map(|&s| s as f32 / 32768.0)
                    .collect();
                let _ = self.tx.send(samples);
            }
            let _ = waveInAddBuffer(self.hin, h, std::mem::size_of::<WAVEHDR>() as u32);
        }
    }

    pub fn stop(&mut self) {
        self.active = false;
        unsafe {
            let _ = waveInStop(self.hin);
            let _ = waveInReset(self.hin);
            let cbsize = std::mem::size_of::<WAVEHDR>() as u32;
            for h in &mut self.hdrs {
                let _ = waveInUnprepareHeader(self.hin, h, cbsize);
            }
            let _ = waveInClose(self.hin);
            self.hdrs.clear();
            self.bufs.clear();
        }
    }
}
