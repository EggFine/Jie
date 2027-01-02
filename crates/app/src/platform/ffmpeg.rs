//! What Linux comes without, and ffmpeg can do where somebody has installed it: the sound that
//! every player knows, and HEVC. It runs as a program of its own, fed and read through pipes.

use crate::platform::Result;
use jie_core::ui::tr;
use jie_film::cut::{Pack, Play, Rate};
use jie_film::mp4::{Codec, Track};
use jie_film::nal;
use jie_film::take::{Kept, Press, RATE, TICKS};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, channel};

/// What it can encode, in its own words. Nothing if it is not there.
fn list() -> &'static str {
    static LIST: OnceLock<String> = OnceLock::new();
    LIST.get_or_init(|| {
        let out = Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    })
}

pub fn has_aac() -> bool {
    list().contains(" aac ")
}

pub fn has_hevc() -> bool {
    list().contains(" libx265 ")
}

struct Pipe {
    child: Child,
    to: Option<ChildStdin>,
    from: Receiver<Vec<u8>>,
    got: Vec<u8>,
}

impl Pipe {
    fn open(args: &[&str]) -> Result<Pipe> {
        let mut child = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| tr("要先装 ffmpeg", "Install ffmpeg first"))?;
        let mut out = child.stdout.take().ok_or("no pipe")?;
        let (tx, from) = channel();
        std::thread::spawn(move || {
            let mut d = vec![0; 1 << 16];
            while let Ok(n @ 1..) = out.read(&mut d) {
                if tx.send(d[..n].to_vec()).is_err() {
                    return;
                }
            }
        });
        Ok(Pipe { to: child.stdin.take(), child, from, got: Vec::new() })
    }

    fn put(&mut self, d: &[u8]) -> Result<()> {
        self.to.as_mut().ok_or("it has ended")?.write_all(d).map_err(|_| "ffmpeg gave up")?;
        while let Ok(d) = self.from.try_recv() {
            self.got.extend(d);
        }
        Ok(())
    }

    /// There is no more to come.
    fn end(&mut self) {
        self.to = None;
        while let Ok(d) = self.from.recv() {
            self.got.extend(d);
        }
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---- sound -------------------------------------------------------------------------------------

const BLOCK: usize = 1024;

struct Aac(Pipe);

pub fn press() -> Result<Box<dyn Press>> {
    let to = ["-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "-", "-c:a", "aac", "-b:a", "192k", "-flush_packets", "1", "-f", "adts", "-"];
    Ok(Box::new(Aac(Pipe::open(&to)?)))
}

impl Aac {
    /// Packets come with a short head each, which says how long they are.
    fn cut(&mut self, out: &mut Vec<Vec<u8>>) {
        let d = &self.0.got;
        let mut at = 0;
        while let Some(h) = d.get(at..at + 7) {
            let n = (h[3] as usize & 3) << 11 | (h[4] as usize) << 3 | h[5] as usize >> 5;
            let Some(p) = d.get(at + 7..at + n.max(7)) else { break };
            out.push(p.to_vec());
            at += n.max(7);
        }
        self.0.got.drain(..at);
    }
}

fn bytes(s: &[i16]) -> Vec<u8> {
    s.iter().flat_map(|v| v.to_le_bytes()).collect()
}

impl Press for Aac {
    fn block(&self) -> usize {
        BLOCK
    }

    fn put(&mut self, block: &[i16], out: &mut Vec<Vec<u8>>) -> Result<()> {
        self.0.put(&bytes(block))?;
        self.cut(out);
        Ok(())
    }

    fn rest(&mut self, out: &mut Vec<Vec<u8>>) -> Result<()> {
        self.0.end();
        self.cut(out);
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        // AAC of the usual kind, 48000, two channels.
        Some(Track { codec: Codec::Aac, setup: vec![0x11, 0x90], rate: RATE, size: (2, 0), name: "" })
    }

    fn early(&self) -> usize {
        1
    }
}

struct Back(Pipe);

pub fn play() -> Result<Box<dyn Play>> {
    Ok(Box::new(Back(Pipe::open(&["-f", "aac", "-i", "-", "-f", "s16le", "-ar", "48000", "-ac", "2", "-flush_packets", "1", "-"])?)))
}

impl Back {
    fn cut(&mut self, out: &mut Vec<i16>) {
        let n = self.0.got.len() / 4 * 4;
        out.extend(self.0.got.drain(..n).as_slice().as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
    }
}

impl Play for Back {
    fn play(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<()> {
        let n = data.len() + 7;
        self.0.put(&[0xFF, 0xF1, 0x4C, 0x80 | (n >> 11) as u8, (n >> 3) as u8, (n as u8) << 5 | 0x1F, 0xFC])?;
        self.0.put(data)?;
        self.cut(out);
        Ok(())
    }

    fn rest(&mut self, out: &mut Vec<i16>) -> Result<()> {
        self.0.end();
        self.cut(out);
        Ok(())
    }
}

// ---- pictures ----------------------------------------------------------------------------------

struct Hevc {
    pipe: Pipe,
    size: (usize, usize),
    /// When those were that have not come out yet.
    times: VecDeque<u64>,
    setup: Option<Vec<u8>>,
}

pub fn pack((w, h): (usize, usize), fps: u32, rate: Rate) -> Result<Box<dyn Pack>> {
    let (size, often) = (format!("{w}x{h}"), fps.to_string());
    let (how, much) = match rate {
        Rate::Good => ("-crf", "22".to_string()),
        Rate::Bits(b) => ("-b:v", b.to_string()),
    };
    let more = format!("bframes=0:aud=1:repeat-headers=1:log-level=none:keyint={}", fps * 5);
    let colors = "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p";
    let args = [
        ["-f", "rawvideo"],
        ["-pix_fmt", "bgr0"],
        ["-s", &size],
        ["-framerate", &often],
        ["-i", "-"],
        ["-vf", colors],
        ["-c:v", "libx265"],
        ["-preset", "fast"],
        [how, &much],
        ["-x265-params", &more],
        ["-colorspace", "bt709"],
        ["-color_primaries", "bt709"],
        ["-color_trc", "bt709"],
        ["-f", "hevc"],
    ];
    let mut args: Vec<&str> = args.into_iter().flatten().collect();
    args.push("-");
    Ok(Box::new(Hevc { pipe: Pipe::open(&args)?, size: (w, h), times: VecDeque::new(), setup: None }))
}

impl Hevc {
    /// Before each picture stands a mark.
    fn cut(&mut self, last: bool, out: &mut Vec<Kept>) {
        const MARK: [u8; 5] = [0, 0, 1, 0x46, 1];
        loop {
            let d = &self.pipe.got;
            let next = d.get(5..).and_then(|r| r.windows(5).position(|w| w == MARK)).map(|n| n + 5);
            let Some(n) = next.or((last && !d.is_empty()).then_some(d.len())) else { return };
            let d: Vec<u8> = self.pipe.got.drain(..n).collect();
            if self.setup.is_none() {
                self.setup = nal::hevc_setup(&d);
            }
            let data = nal::packed(&d, true);
            if !data.is_empty() {
                let at = self.times.pop_front().unwrap_or(0);
                out.push(Kept { at, key: nal::is_key(&d, true), data });
            }
        }
    }
}

impl Pack for Hevc {
    fn pack(&mut self, px: &[u32], at: u64, out: &mut Vec<Kept>) -> Result<()> {
        self.times.push_back(at);
        for part in px.chunks(1 << 16) {
            let d: Vec<u8> = part.iter().flat_map(|p| p.to_le_bytes()).collect();
            self.pipe.put(&d)?;
        }
        self.cut(false, out);
        Ok(())
    }

    fn rest(&mut self, out: &mut Vec<Kept>) -> Result<()> {
        self.pipe.end();
        self.cut(true, out);
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        let size = (self.size.0 as u32, self.size.1 as u32);
        Some(Track { codec: Codec::Hevc, setup: self.setup.clone()?, rate: TICKS, size, name: "Picture" })
    }
}
