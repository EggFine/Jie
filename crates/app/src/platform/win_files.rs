//! Files on Windows: every kind of picture the system reads and writes, dragging them out,
//! sharing them, and the menus that lead to Jie.

use super::*;
use jie_core::formats::Format;
use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::StorageFolder;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, DoDragDrop, IDropSource, IDropSource_Impl};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Variant::*;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PSGetPropertyKeyFromName};
use windows::core::{GUID, HRESULT, Interface};

fn factory() -> Result<IWICImagingFactory> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        Ok(CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?)
    }
}

/// Any picture the system has a reader for.
pub fn decode(f: &Path) -> Result<Image> {
    unsafe {
        let wic = factory()?;
        let d = wic
            .CreateDecoderFromFilename(&HSTRING::from(f.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .map_err(|_| tr("打不开这个文件", "This file cannot be opened"))?;
        let frame = d.GetFrame(0)?;
        // Cameras store which side is up instead of turning the picture.
        let mut side = PROPVARIANT::default();
        let turn = frame.GetMetadataQueryReader().and_then(|m| m.GetMetadataByName(w!("System.Photo.Orientation"), &mut side));
        let turn = turn.ok().and_then(|_| u16::try_from(&side).ok()).unwrap_or(1);
        let c = wic.CreateFormatConverter()?;
        c.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0, 0);
        c.GetSize(&mut w, &mut h)?;
        if w as u64 * h as u64 > 1 << 29 {
            return Err("the picture is too large".into());
        }
        let mut img = Image::new(w as i32, h as i32);
        let bytes = std::slice::from_raw_parts_mut(img.px.as_mut_ptr().cast::<u8>(), img.px.len() * 4);
        c.CopyPixels(std::ptr::null(), w * 4, bytes)?;
        Ok(img.upright(turn))
    }
}

/// HEIC and AVIF, when the codecs from the Store are installed.
pub fn encode(img: &Image, f: Format) -> Result<Vec<u8>> {
    unsafe {
        let wic = factory()?;
        let none = |_| tr("系统里没有装这种格式的编码器", "Windows has no codec installed for this format");
        let to: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let e = wic.CreateEncoder(&GUID_ContainerFormatHeif, std::ptr::null()).map_err(none)?;
        e.Initialize(&to, WICBitmapEncoderNoCache)?;
        let (mut frame, mut how) = (None, None);
        e.CreateNewFrame(&mut frame, &mut how)?;
        let (frame, how) = (frame.ok_or("no frame")?, how.ok_or("no options")?);
        let set = |name: PCWSTR, v: VARIANT| {
            let p = PROPBAG2 { pstrName: PWSTR(name.0 as *mut u16), ..Default::default() };
            how.Write(1, &p, &v)
        };
        set(w!("HeifCompressionMethod"), VARIANT::from(if f == Format::Avif { 3u8 } else { 2u8 })).map_err(none)?;
        set(w!("ImageQuality"), VARIANT::from(0.9f32))?;
        frame.Initialize(&how).map_err(none)?;
        frame.SetSize(img.w as u32, img.h as u32)?;
        let mut kind: GUID = GUID_WICPixelFormat32bppPBGRA;
        frame.SetPixelFormat(&mut kind)?;
        let bytes = std::slice::from_raw_parts(img.px.as_ptr().cast::<u8>(), img.px.len() * 4);
        let bmp = wic.CreateBitmapFromMemory(img.w as u32, img.h as u32, &GUID_WICPixelFormat32bppPBGRA, img.w as u32 * 4, bytes)?;
        if kind == GUID_WICPixelFormat32bppPBGRA {
            frame.WriteSource(&bmp, std::ptr::null())?;
        } else {
            let c = wic.CreateFormatConverter()?;
            c.Initialize(&bmp, &kind, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            frame.WriteSource(&c, std::ptr::null())?;
        }
        frame.Commit().map_err(none)?;
        e.Commit()?;
        let g = GetHGlobalFromStream(&to)?;
        let mut size = 0;
        to.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        let mut d = from_global(HANDLE(g.0));
        d.truncate(size as usize);
        Ok(d)
    }
}

/// Only trying tells: what is listed may lack the part that comes from the Store.
pub fn can_encode() -> Vec<Format> {
    let small = Image::filled(64, 64, 0xFF336699);
    [Format::Heic, Format::Avif].into_iter().filter(|f| encode(&small, *f).is_ok_and(|d| !d.is_empty())).collect()
}

/// Says when a drag is over.
#[windows::core::implement(IDropSource)]
struct Hand;

impl IDropSource_Impl for Hand_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        #[cfg(debug_assertions)]
        unsafe {
            let (c, mut class) = (GetCapture(), [0u16; 60]);
            let n = GetClassNameW(c, &mut class) as usize;
            let k = [VK_ESCAPE, VK_RBUTTON, VK_MBUTTON, VK_RETURN].map(|k| (GetKeyState(k.0 as i32), GetAsyncKeyState(k.0 as i32)));
            eprintln!("hand: {} {:x} capture {c:?} {} {k:?}", esc.as_bool(), keys.0, String::from_utf16_lossy(&class[..n]));
        }
        match () {
            _ if esc.as_bool() => DRAGDROP_S_CANCEL,
            _ if keys.0 & MK_LBUTTON.0 == 0 => DRAGDROP_S_DROP,
            _ => S_OK,
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Carry a file with the pointer. The shell could make the picture that goes with it, but
/// takes its time to, and by then the button may be up again.
pub fn drag(from: HWND, f: &Path, small: &Image) -> Result<bool> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(f.as_os_str()), None)?;
        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
        let helper: Result<IDragSourceHelper> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).map_err(Into::into);
        if let (Ok(h), Ok(s)) = (helper, Surface::new(small.w, small.h)) {
            s.px().copy_from_slice(&small.px);
            let pic = SHDRAGIMAGE {
                sizeDragImage: SIZE { cx: small.w, cy: small.h },
                ptOffset: POINT { x: small.w / 2, y: small.h / 2 },
                hbmpDragImage: s.into_bitmap(),
                // None: it has an alpha channel.
                crColorKey: COLORREF(u32::MAX),
            };
            // It keeps the picture when it takes it.
            if h.InitializeFromBitmap(&pic, &data).is_err() {
                let _ = DeleteObject(pic.hbmpDragImage.into());
            }
        }
        #[cfg(debug_assertions)]
        let way = std::env::var("JIE_DRAG").unwrap_or_default();
        #[cfg(not(debug_assertions))]
        let way = "";
        // A program in the background only hears of the mouse above its own windows, and the
        // system takes that for a drag given up.
        let front = GetForegroundWindow();
        let (me, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(front, None));
        let joined = way == "join" && AttachThreadInput(me, other, true).as_bool();
        if way != "join" {
            let _ = SetForegroundWindow(from);
        }
        #[cfg(debug_assertions)]
        eprintln!("hand: front {front:?} now {:?} joined {joined}", GetForegroundWindow());
        let _ = ReleaseCapture();
        let mut done = DROPEFFECT_NONE;
        let r = DoDragDrop(&data, &IDropSource::from(Hand), DROPEFFECT_COPY, &mut done);
        #[cfg(debug_assertions)]
        eprintln!("hand: {way} {r:?} {done:?} left {:x} {:x}", GetKeyState(1), GetAsyncKeyState(1));
        if joined {
            let _ = AttachThreadInput(me, other, false);
        } else if done == DROPEFFECT_NONE {
            let _ = SetForegroundWindow(front);
        }
        r.ok()?;
        Ok(done != DROPEFFECT_NONE)
    }
}

/// Stays on the thread it was made on: the one with the windows, which also gets the question.
struct Here<T>(T);
unsafe impl<T> Send for Here<T> {}
unsafe impl<T> Sync for Here<T> {}

impl<T> Here<T> {
    fn get(&self) -> &T {
        &self.0
    }
}

/// The system's own window for sharing.
pub fn share(h: HWND, f: &Path) -> Result<()> {
    // Windows Server has no such window.
    if !DataTransferManager::IsSupported()? {
        return Err("no sharing here".into());
    }
    // The list it wants is the contents of a folder that holds nothing else.
    let dir = f.parent().unwrap_or(f).join("share");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(f, dir.join(f.file_name().ok_or("no name")?))?;
    let all = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(dir.as_os_str()))?.join()?.GetItemsAsyncOverloadDefaultStartAndCount()?.join()?;
    let all = Here(all);
    let interop: IDataTransferManagerInterop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    unsafe {
        let m: DataTransferManager = interop.GetForWindow(h)?;
        m.DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, a| {
            let data = a.ok()?.Request()?.Data()?;
            data.Properties()?.SetTitle(&HSTRING::from(tr("截图", "Screenshot")))?;
            data.SetStorageItemsReadOnly(all.get())
        }))?;
        interop.ShowShareUIForWindow(h)?;
    }
    Ok(())
}

pub fn wallpaper() -> Option<PathBuf> {
    let mut b = [0u16; 1024];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr().cast()), Default::default()).ok()? };
    let n = b.iter().position(|c| *c == 0)?;
    let p = PathBuf::from(String::from_utf16_lossy(&b[..n]));
    if p.is_file() {
        return Some(p);
    }
    // A theme's file may be gone; the copy in use is always here.
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Microsoft\\Windows\\Themes\\TranscodedWallpaper")).filter(|p| p.is_file())
}

// ---- entries in the registry ------------------------------------------------------------

fn set(key: &str, name: &str, value: &str) -> Result<()> {
    let (k, n, v) = (wide(key), wide(name), wide(value));
    let n = if name.is_empty() { PCWSTR::null() } else { PCWSTR(n.as_ptr()) };
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), n, REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2).ok()? };
    Ok(())
}

/// A row in the menu of every picture, "open with", and `jie://` addresses.
pub fn file_menu(on: bool) -> Result<()> {
    let exe = std::env::current_exe()?.display().to_string();
    let classes = "Software\\Classes";
    let roots = ["SystemFileAssociations\\image\\shell\\Jie", "Applications\\jie.exe", "jie"].map(|k| format!("{classes}\\{k}"));
    if on {
        let [menu, open, link] = &roots;
        set(menu, "MUIVerb", tr("用 Jie 取字", "Copy text with Jie"))?;
        set(menu, "Icon", &exe)?;
        set(&format!("{menu}\\command"), "", &format!("\"{exe}\" ocr \"%1\""))?;
        set(open, "FriendlyAppName", tr("截 Jie", "Jie"))?;
        set(&format!("{open}\\shell\\open\\command"), "", &format!("\"{exe}\" edit \"%1\""))?;
        for e in [".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tif", ".tiff", ".heic", ".avif"] {
            set(&format!("{open}\\SupportedTypes"), e, "")?;
        }
        set(link, "", "URL:Jie")?;
        set(link, "URL Protocol", "")?;
        set(&format!("{link}\\shell\\open\\command"), "", &format!("\"{exe}\" \"%1\""))?;
    } else {
        for r in &roots {
            let k = wide(r);
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()));
            }
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

const KEYS: PCWSTR = w!("Control Panel\\Keyboard");
const SNIP: PCWSTR = w!("PrintScreenKeyForSnippingEnabled");
/// Where Jie remembers that it was the one who changed that.
const OWN: PCWSTR = w!("Software\\Jie");

/// Windows 11 opens its own tool with Print Screen, unless told not to.
pub fn print_key(on: bool) -> Result<()> {
    let read = |k: PCWSTR| unsafe {
        let (mut v, mut n) = (0u32, 4u32);
        RegGetValueW(HKEY_CURRENT_USER, k, SNIP, RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n)).is_ok().then_some(v)
    };
    let write = |k: PCWSTR, v: u32| unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, k, SNIP, REG_DWORD.0, Some((&raw const v).cast()), 4).ok() };
    unsafe {
        if on && read(KEYS) != Some(0) {
            // 2 stands for: there was nothing before.
            write(OWN, read(KEYS).unwrap_or(2))?;
            write(KEYS, 0)?;
        } else if !on && let Some(old) = read(OWN) {
            if old == 2 {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEYS, SNIP);
            } else {
                write(KEYS, old)?;
            }
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, OWN);
        }
    }
    Ok(())
}

/// What the program's icon on the taskbar offers with a right click.
pub fn jump_list() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        let mut slots = 0;
        let _gone: IObjectArray = list.BeginList(&mut slots)?;
        let all: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
        let mut title = PROPERTYKEY::default();
        PSGetPropertyKeyFromName(w!("System.Title"), &mut title)?;
        for (cmd, name) in [
            ("shot", tr("截图", "Screenshot")),
            ("screen", tr("整个屏幕", "Whole screen")),
            ("scroll", tr("长截图", "Scrolling capture")),
            ("ocr", tr("识别文字", "Read text")),
            ("history", tr("历史", "History")),
            ("settings", tr("设置", "Settings")),
        ] {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&exe)?;
            link.SetArguments(&HSTRING::from(cmd))?;
            link.SetIconLocation(&exe, 0)?;
            let store: IPropertyStore = link.cast()?;
            store.SetValue(&title, &PROPVARIANT::from(name))?;
            store.Commit()?;
            all.AddObject(&link)?;
        }
        let all: IObjectArray = all.cast()?;
        list.AddUserTasks(&all)?;
        list.CommitList()?;
    }
    Ok(())
}

/// The list that shows the icons of the desktop.
fn icons() -> Option<HWND> {
    unsafe {
        let view = |p: HWND| FindWindowExW(Some(p), None, w!("SHELLDLL_DefView"), PCWSTR::null()).ok();
        let mut found = FindWindowW(w!("Progman"), PCWSTR::null()).ok().and_then(view);
        let mut w = None;
        while found.is_none() {
            // It moves into another window while a slide show runs.
            w = FindWindowExW(None, w, w!("WorkerW"), PCWSTR::null()).ok();
            found = view(w?);
        }
        FindWindowExW(found, None, w!("SysListView32"), PCWSTR::null()).ok().filter(|h| IsWindowVisible(*h).as_bool())
    }
}

/// Hides the icons for as long as it lives.
pub struct Bare(Option<HWND>);

impl Bare {
    pub fn desktop() -> Bare {
        let h = icons();
        if let Some(h) = h {
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
        Bare(h)
    }
}

impl Drop for Bare {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNA);
            }
        }
    }
}
