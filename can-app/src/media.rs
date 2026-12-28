//! Android's own decoders, for what the built-in ones cannot read: opus, and odd files.
#![allow(non_camel_case_types)]
use std::ffi::{CStr, c_char, c_void};
use std::fs::File;
use std::os::fd::AsRawFd;

type Ptr = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct BufferInfo {
    offset: i32,
    size: i32,
    time: i64,
    flags: u32,
}
#[link(name = "mediandk")]
unsafe extern "C" {
    fn AMediaExtractor_new() -> Ptr;
    fn AMediaExtractor_delete(e: Ptr) -> i32;
    fn AMediaExtractor_setDataSourceFd(e: Ptr, fd: i32, offset: i64, length: i64) -> i32;
    fn AMediaExtractor_getTrackCount(e: Ptr) -> usize;
    fn AMediaExtractor_getTrackFormat(e: Ptr, i: usize) -> Ptr;
    fn AMediaExtractor_selectTrack(e: Ptr, i: usize) -> i32;
    fn AMediaExtractor_readSampleData(e: Ptr, buf: *mut u8, size: usize) -> isize;
    fn AMediaExtractor_getSampleTime(e: Ptr) -> i64;
    fn AMediaExtractor_advance(e: Ptr) -> bool;
    fn AMediaExtractor_seekTo(e: Ptr, us: i64, mode: i32) -> i32;
    fn AMediaFormat_delete(f: Ptr) -> i32;
    fn AMediaFormat_getString(f: Ptr, name: *const c_char, out: *mut *const c_char) -> bool;
    fn AMediaFormat_getInt32(f: Ptr, name: *const c_char, out: *mut i32) -> bool;
    fn AMediaFormat_getInt64(f: Ptr, name: *const c_char, out: *mut i64) -> bool;
    fn AMediaCodec_createDecoderByType(mime: *const c_char) -> Ptr;
    fn AMediaCodec_delete(c: Ptr) -> i32;
    fn AMediaCodec_configure(c: Ptr, f: Ptr, surface: Ptr, crypto: Ptr, flags: u32) -> i32;
    fn AMediaCodec_start(c: Ptr) -> i32;
    fn AMediaCodec_stop(c: Ptr) -> i32;
    fn AMediaCodec_dequeueInputBuffer(c: Ptr, us: i64) -> isize;
    fn AMediaCodec_getInputBuffer(c: Ptr, i: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_queueInputBuffer(c: Ptr, i: usize, offset: i64, size: usize, time: u64, flags: u32) -> i32;
    fn AMediaCodec_dequeueOutputBuffer(c: Ptr, info: *mut BufferInfo, us: i64) -> isize;
    fn AMediaCodec_getOutputBuffer(c: Ptr, i: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_getOutputFormat(c: Ptr) -> Ptr;
    fn AMediaCodec_releaseOutputBuffer(c: Ptr, i: usize, render: bool) -> i32;
}
const END: u32 = 4;
const FORMAT_CHANGED: isize = -2;

struct Format(Ptr);
impl Format {
    fn int(&self, name: &CStr) -> Option<i32> {
        let mut v = 0;
        unsafe { AMediaFormat_getInt32(self.0, name.as_ptr(), &mut v) }.then_some(v)
    }
}
impl Drop for Format {
    fn drop(&mut self) {
        unsafe { AMediaFormat_delete(self.0) };
    }
}

pub struct Media {
    extractor: Ptr,
    codec: Ptr,
    pub dur: f64,
    _file: File,
}
impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            if !self.codec.is_null() {
                AMediaCodec_stop(self.codec);
                AMediaCodec_delete(self.codec);
            }
            AMediaExtractor_delete(self.extractor);
        }
    }
}

impl Media {
    pub fn open(file: File) -> Option<Media> {
        let len = file.metadata().ok()?.len() as i64;
        unsafe {
            let mut m = Media { extractor: AMediaExtractor_new(), codec: std::ptr::null_mut(), dur: 0.0, _file: file };
            if AMediaExtractor_setDataSourceFd(m.extractor, m._file.as_raw_fd(), 0, len) != 0 {
                return None;
            }
            for i in 0..AMediaExtractor_getTrackCount(m.extractor) {
                let f = Format(AMediaExtractor_getTrackFormat(m.extractor, i));
                let mut mime = std::ptr::null();
                if !AMediaFormat_getString(f.0, c"mime".as_ptr(), &mut mime) || !CStr::from_ptr(mime).to_bytes().starts_with(b"audio/") {
                    continue;
                }
                let mut us = 0i64;
                AMediaFormat_getInt64(f.0, c"durationUs".as_ptr(), &mut us);
                m.dur = us as f64 / 1e6;
                m.codec = AMediaCodec_createDecoderByType(mime);
                let null = std::ptr::null_mut();
                if m.codec.is_null() || AMediaCodec_configure(m.codec, f.0, null, null, 0) != 0 || AMediaExtractor_selectTrack(m.extractor, i) != 0 || AMediaCodec_start(m.codec) != 0 {
                    return None;
                }
                return Some(m);
            }
        }
        None
    }

    /// Gives give(rate, channels, samples) everything from `start` seconds on, until it returns false.
    pub fn play(&mut self, start: f64, mut give: impl FnMut(u32, usize, &[f32]) -> bool) {
        let from = (start * 1e6) as i64;
        let (mut rate, mut channels, mut float, mut fed, mut idle) = (48000, 2, false, false, 0);
        let mut all = vec![];
        unsafe {
            if start > 0.0 {
                AMediaExtractor_seekTo(self.extractor, from, 0); // to the sync point before it
            }
            while idle < 300 {
                if !fed {
                    let i = AMediaCodec_dequeueInputBuffer(self.codec, 2000);
                    if i >= 0 {
                        let mut size = 0;
                        let buf = AMediaCodec_getInputBuffer(self.codec, i as usize, &mut size);
                        let n = AMediaExtractor_readSampleData(self.extractor, buf, size);
                        let time = AMediaExtractor_getSampleTime(self.extractor).max(0) as u64;
                        fed = n < 0;
                        AMediaCodec_queueInputBuffer(self.codec, i as usize, 0, n.max(0) as usize, time, if fed { END } else { 0 });
                        AMediaExtractor_advance(self.extractor);
                    }
                }
                let mut info = BufferInfo::default();
                let i = AMediaCodec_dequeueOutputBuffer(self.codec, &mut info, 10000);
                if i == FORMAT_CHANGED {
                    let f = Format(AMediaCodec_getOutputFormat(self.codec));
                    rate = f.int(c"sample-rate").unwrap_or(rate);
                    channels = f.int(c"channel-count").unwrap_or(channels).max(1);
                    float = f.int(c"pcm-encoding") == Some(4);
                }
                if i < 0 {
                    idle += 1;
                    continue;
                }
                idle = 0;
                let mut size = 0;
                let p = AMediaCodec_getOutputBuffer(self.codec, i as usize, &mut size);
                let mut go = true;
                if !p.is_null() && info.size > 0 {
                    let raw = std::slice::from_raw_parts(p.add(info.offset as usize), info.size as usize);
                    all.clear();
                    if float {
                        all.extend(raw.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())));
                    } else {
                        all.extend(raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0));
                    }
                    let early = ((from - info.time).max(0) as f64 / 1e6 * rate as f64) as usize * channels as usize;
                    if early < all.len() {
                        go = give(rate as u32, channels as usize, &all[early..]);
                    }
                }
                AMediaCodec_releaseOutputBuffer(self.codec, i as usize, false);
                if !go || info.flags & END != 0 {
                    return;
                }
            }
        }
    }
}
