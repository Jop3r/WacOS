use comum::from_w;
use comum::windows::core::*;
use comum::windows::Win32::Devices::Display::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use std::mem::size_of;

#[derive(Clone)]
pub struct Display {
    pub id: String,
    pub active: bool,
    pub source: String,
    pub name: String,
    pub gpu: String,
    pub mode: DEVMODEW,
    pub path: DISPLAYCONFIG_PATH_INFO,
    pub native: (u32, u32),
    pub signal: Option<DISPLAYCONFIG_VIDEO_SIGNAL_INFO>,
}

pub fn paths(
    flags: QUERY_DISPLAY_CONFIG_FLAGS,
) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    for _ in 0..4 {
        let (mut np, mut nm) = (0, 0);
        unsafe {
            if GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) != ERROR_SUCCESS {
                return None;
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
            let status = QueryDisplayConfig(
                flags,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                None,
            );
            if status == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if status != ERROR_SUCCESS {
                return None;
            }
            paths.truncate(np as usize);
            modes.truncate(nm as usize);
            return Some((paths, modes));
        }
    }
    None
}

fn devmode() -> DEVMODEW {
    DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    }
}

pub fn current(source: &str) -> Option<DEVMODEW> {
    let source = HSTRING::from(source);
    let mut mode = devmode();
    unsafe {
        EnumDisplaySettingsExW(
            &source,
            ENUM_CURRENT_SETTINGS,
            &mut mode,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
        .as_bool()
        .then_some(mode)
    }
}

pub fn modes(source: &str) -> Vec<DEVMODEW> {
    let source = HSTRING::from(source);
    let mut modes = Vec::new();
    for index in 0.. {
        let mut mode = devmode();
        if !unsafe {
            EnumDisplaySettingsExW(
                &source,
                ENUM_DISPLAY_SETTINGS_MODE(index),
                &mut mode,
                ENUM_DISPLAY_SETTINGS_FLAGS(0),
            )
            .as_bool()
        } {
            break;
        }
        modes.push(mode);
    }
    modes
}

pub fn displays() -> Vec<Display> {
    let Some((active_paths, modes)) = paths(QDC_ONLY_ACTIVE_PATHS) else {
        return Vec::new();
    };
    let mut adapters = std::collections::HashMap::new();
    unsafe {
        for index in 0.. {
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            if !EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0).as_bool() {
                break;
            }
            adapters.insert(from_w(&device.DeviceName), from_w(&device.DeviceString));
        }
        let mut known = std::collections::HashSet::new();
        let mut candidates = active_paths;
        if let Some((available, _)) = paths(QDC_ALL_PATHS) {
            candidates.extend(available.into_iter().filter(|path| {
                path.targetInfo.targetAvailable.as_bool()
                    && path.flags & DISPLAYCONFIG_PATH_ACTIVE == 0
            }));
        }
        candidates
            .into_iter()
            .filter_map(|path| {
                let active = path.flags & DISPLAYCONFIG_PATH_ACTIVE != 0;
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
                        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                        path.sourceInfo.adapterId,
                        path.sourceInfo.id,
                    ),
                    ..Default::default()
                };
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                    return None;
                }
                let source = from_w(&source.viewGdiDeviceName);
                let mode = if active { current(&source)? } else { devmode() };
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                    header: header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(
                        DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                        path.targetInfo.adapterId,
                        path.targetInfo.id,
                    ),
                    ..Default::default()
                };
                let _ = DisplayConfigGetDeviceInfo(&mut target.header);
                let mut name = from_w(&target.monitorFriendlyDeviceName);
                if name.is_empty() {
                    let mut device = DISPLAY_DEVICEW {
                        cb: size_of::<DISPLAY_DEVICEW>() as u32,
                        ..Default::default()
                    };
                    let source_w = HSTRING::from(&source);
                    if EnumDisplayDevicesW(&source_w, 0, &mut device, 0).as_bool() {
                        name = from_w(&device.DeviceString);
                    }
                }
                let mut id = from_w(&target.monitorDevicePath);
                if id.is_empty() {
                    id = format!("{}:{}", source, path.targetInfo.id);
                }
                if !known.insert(id.clone()) {
                    return None;
                }
                let mut preferred = DISPLAYCONFIG_TARGET_PREFERRED_MODE {
                    header: header::<DISPLAYCONFIG_TARGET_PREFERRED_MODE>(
                        DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE,
                        path.targetInfo.adapterId,
                        path.targetInfo.id,
                    ),
                    ..Default::default()
                };
                let native = if DisplayConfigGetDeviceInfo(&mut preferred.header) == 0 {
                    if orientation(&mode).is_multiple_of(2) {
                        (preferred.width, preferred.height)
                    } else {
                        (preferred.height, preferred.width)
                    }
                } else {
                    (0, 0)
                };
                let signal = modes
                    .get(path.targetInfo.Anonymous.modeInfoIdx as usize)
                    .filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET)
                    .map(|m| m.Anonymous.targetMode.targetVideoSignalInfo);
                let gpu = adapters.get(&source).cloned().unwrap_or_default();
                Some(Display {
                    id,
                    active,
                    source,
                    name,
                    gpu,
                    mode,
                    path,
                    native,
                    signal,
                })
            })
            .collect()
    }
}

pub fn header<T>(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    adapter: LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: adapter,
        id,
    }
}

pub fn position(mode: &DEVMODEW) -> POINT {
    let p = unsafe { mode.Anonymous1.Anonymous2.dmPosition };
    POINT { x: p.x, y: p.y }
}

pub fn orientation(mode: &DEVMODEW) -> u32 {
    unsafe { mode.Anonymous1.Anonymous2.dmDisplayOrientation.0 }
}

pub fn rotate(mut mode: DEVMODEW, orientation: u32) -> DEVMODEW {
    if (self::orientation(&mode) ^ orientation) & 1 != 0 {
        std::mem::swap(&mut mode.dmPelsWidth, &mut mode.dmPelsHeight);
    }
    mode.Anonymous1.Anonymous2.dmDisplayOrientation = DEVMODE_DISPLAY_ORIENTATION(orientation);
    mode.dmFields = DM_DISPLAYORIENTATION | DM_PELSWIDTH | DM_PELSHEIGHT;
    mode
}

pub fn apply_mode(display: &Display, mode: &DEVMODEW) -> bool {
    unsafe {
        let source = HSTRING::from(&display.source);
        ChangeDisplaySettingsExW(&source, Some(mode), None, CDS_TEST, None)
            == DISP_CHANGE_SUCCESSFUL
            && ChangeDisplaySettingsExW(&source, Some(mode), None, CDS_UPDATEREGISTRY, None)
                == DISP_CHANGE_SUCCESSFUL
    }
}

pub fn position_displays(
    displays: &[Display],
    selected: &Display,
    target: POINT,
    primary: bool,
) -> bool {
    let mut entries = Vec::new();
    let origin = position(&selected.mode);
    for display in displays.iter().filter(|d| d.active) {
        if entries
            .iter()
            .any(|(source, _, _, _)| source == &display.source)
        {
            continue;
        }
        let mut mode = display.mode;
        let old = position(&mode);
        let chosen = display.source == selected.source;
        mode.Anonymous1.Anonymous2.dmPosition = if primary {
            POINTL {
                x: old.x - origin.x,
                y: old.y - origin.y,
            }
        } else if chosen {
            POINTL {
                x: target.x,
                y: target.y,
            }
        } else {
            continue;
        };
        mode.dmFields = DM_POSITION;
        entries.push((
            display.source.clone(),
            mode,
            display.mode,
            chosen && primary,
        ));
    }
    unsafe {
        let change = |source: &str, mode: &DEVMODEW, flags| {
            ChangeDisplaySettingsExW(&HSTRING::from(source), Some(mode), None, flags, None)
                == DISP_CHANGE_SUCCESSFUL
        };
        if !entries
            .iter()
            .all(|(source, mode, _, _)| change(source, mode, CDS_TEST))
        {
            return false;
        }
        let flags = CDS_UPDATEREGISTRY | CDS_NORESET;
        let commit = || {
            ChangeDisplaySettingsExW(PCWSTR::null(), None, None, CDS_TYPE(0), None)
                == DISP_CHANGE_SUCCESSFUL
        };
        if entries.iter().all(|(source, mode, _, main)| {
            change(
                source,
                mode,
                if *main {
                    flags | CDS_SET_PRIMARY
                } else {
                    flags
                },
            )
        }) && commit()
        {
            return true;
        }
        for (source, _, original, _) in &entries {
            let mut mode = *original;
            mode.dmFields = DM_POSITION;
            let old = position(original);
            change(
                source,
                &mode,
                if old.x == 0 && old.y == 0 {
                    flags | CDS_SET_PRIMARY
                } else {
                    flags
                },
            );
        }
        commit();
        false
    }
}

pub fn topology(display: &Display, option: i32) -> bool {
    unsafe {
        if option != 2 {
            let flag = if option == 0 {
                SDC_TOPOLOGY_EXTEND
            } else {
                SDC_TOPOLOGY_CLONE
            };
            return SetDisplayConfig(None, None, flag | SDC_APPLY) == 0;
        }
        let mut path = display.path;
        path.flags |= DISPLAYCONFIG_PATH_ACTIVE;
        path.sourceInfo.Anonymous.modeInfoIdx = u32::MAX;
        path.targetInfo.Anonymous.modeInfoIdx = u32::MAX;
        let paths = [path];
        let flags = SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES;
        SetDisplayConfig(Some(&paths), None, flags | SDC_VALIDATE) == 0
            && SetDisplayConfig(Some(&paths), None, flags | SDC_APPLY | SDC_SAVE_TO_DATABASE) == 0
    }
}

pub const SCALES: [i32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

#[repr(C)]
struct GetScale {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    min: i32,
    current: i32,
    max: i32,
}
#[repr(C)]
struct SetValue {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: i32,
}

pub fn scale(display: &Display) -> Option<(usize, usize, usize)> {
    let source = display.path.sourceInfo;
    let mut packet = GetScale {
        header: header::<GetScale>(
            DISPLAYCONFIG_DEVICE_INFO_TYPE(-3),
            source.adapterId,
            source.id,
        ),
        min: 0,
        current: 0,
        max: 0,
    };
    if unsafe { DisplayConfigGetDeviceInfo(&mut packet.header) } != 0 {
        return None;
    }
    let recommended = usize::try_from(packet.min.checked_neg()?).ok()?;
    let index = |relative: i32| {
        (relative as i64 + recommended as i64).clamp(0, SCALES.len() as i64 - 1) as usize
    };
    let max = index(packet.max);
    (recommended <= max).then(|| (index(packet.current).min(max), recommended, max))
}

pub fn set_scale(display: &Display, index: i32) -> bool {
    let Some((_, recommended, max)) = scale(display) else {
        return false;
    };
    if !(0..=max as i32).contains(&index) {
        return false;
    }
    let source = display.path.sourceInfo;
    let packet = SetValue {
        header: header::<SetValue>(
            DISPLAYCONFIG_DEVICE_INFO_TYPE(-4),
            source.adapterId,
            source.id,
        ),
        value: index - recommended as i32,
    };
    unsafe { DisplayConfigSetDeviceInfo(&packet.header) == 0 }
}

#[derive(Clone, Copy)]
pub struct Color {
    pub modern: bool,
    pub bits: u32,
    pub encoding: i32,
    pub mode: i32,
    pub hdr_supported: bool,
    pub hdr_enabled: bool,
    pub wcg_supported: bool,
    pub wcg_enabled: bool,
}

// Windows SDK 26100 wingdi.h. windows 0.58 predates these packet types.
const GET_ADVANCED_COLOR_INFO_2: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
const SET_HDR_STATE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(16);
const SET_WCG_STATE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(17);

#[repr(C)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    encoding: i32,
    bits: u32,
    mode: i32,
}

pub fn color(display: &Display) -> Option<Color> {
    let target = display.path.targetInfo;
    let mut packet = AdvancedColorInfo2 {
        header: header::<AdvancedColorInfo2>(
            GET_ADVANCED_COLOR_INFO_2,
            target.adapterId,
            target.id,
        ),
        flags: 0,
        encoding: 0,
        bits: 0,
        mode: 0,
    };
    if unsafe { DisplayConfigGetDeviceInfo(&mut packet.header) } == 0 {
        return Some(Color {
            modern: true,
            bits: packet.bits,
            encoding: packet.encoding,
            mode: packet.mode,
            hdr_supported: packet.flags & 0x18 == 0x10,
            hdr_enabled: packet.flags & 0x20 != 0,
            wcg_supported: packet.flags & 0x48 == 0x40,
            wcg_enabled: packet.flags & 0x80 != 0,
        });
    }
    let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            target.adapterId,
            target.id,
        ),
        ..Default::default()
    };
    unsafe {
        (DisplayConfigGetDeviceInfo(&mut color.header) == 0).then(|| {
            let flags = color.Anonymous.value;
            Color {
                modern: false,
                bits: color.bitsPerColorChannel,
                encoding: color.colorEncoding.0,
                mode: if flags & 2 != 0 { 2 } else { 0 },
                hdr_supported: flags & 9 == 1,
                hdr_enabled: flags & 2 != 0,
                wcg_supported: false,
                wcg_enabled: false,
            }
        })
    }
}

fn set_color(display: &Display, kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, enabled: bool) -> bool {
    let target = display.path.targetInfo;
    let packet = SetValue {
        header: header::<SetValue>(kind, target.adapterId, target.id),
        value: i32::from(enabled),
    };
    unsafe { DisplayConfigSetDeviceInfo(&packet.header) == 0 }
}

pub fn set_hdr(display: &Display, enabled: bool, modern: bool) -> bool {
    set_color(
        display,
        if modern {
            SET_HDR_STATE
        } else {
            DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE
        },
        enabled,
    )
}

pub fn set_wcg(display: &Display, enabled: bool) -> bool {
    set_color(display, SET_WCG_STATE, enabled)
}

pub fn color_profiles(display: &Display) -> Vec<String> {
    use comum::windows::Win32::UI::ColorSystem::*;
    let device = HSTRING::from(&display.id);
    let query = ENUMTYPEW {
        dwSize: size_of::<ENUMTYPEW>() as u32,
        dwVersion: ENUM_TYPE_VERSION,
        dwFields: ET_DEVICENAME,
        pDeviceName: PCWSTR(device.as_ptr()),
        ..Default::default()
    };
    let (mut size, mut count) = (0, 0);
    unsafe {
        let _ = EnumColorProfilesW(PCWSTR::null(), &query, None, &mut size, Some(&mut count));
        if size == 0 || size > 1_048_576 {
            return Vec::new();
        }
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        if !EnumColorProfilesW(
            PCWSTR::null(),
            &query,
            Some(data.as_mut_ptr().cast()),
            &mut size,
            Some(&mut count),
        )
        .as_bool()
        {
            return Vec::new();
        }
        data.split(|&v| v == 0)
            .take(count as usize)
            .filter(|v| !v.is_empty())
            .map(from_w)
            .collect()
    }
}

type BrightnessId = (String, String);

#[derive(Default)]
struct Brightness {
    value: Option<f32>,
    pending: Option<f32>,
    running: bool,
}

static BRIGHTNESS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<BrightnessId, Brightness>>,
> = std::sync::LazyLock::new(Default::default);

fn with_physical_monitor(
    id: &BrightnessId,
    action: impl FnOnce(HANDLE) -> Option<f32>,
) -> Option<f32> {
    let displays = displays();
    let display = displays
        .iter()
        .find(|display| display.id == id.0 && display.source == id.1)?;
    // A duplicated source can have multiple physical handles with no stable target ordering.
    if displays
        .iter()
        .filter(|d| d.active && d.source == display.source)
        .count()
        != 1
    {
        return None;
    }
    unsafe {
        let monitor = MonitorFromPoint(position(&display.mode), MONITOR_DEFAULTTONULL);
        let mut count = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).ok()?;
        if count != 1 {
            return None;
        }
        let mut physical = [PHYSICAL_MONITOR::default()];
        GetPhysicalMonitorsFromHMONITOR(monitor, &mut physical).ok()?;
        let result = action(physical[0].hPhysicalMonitor);
        let _ = DestroyPhysicalMonitors(&physical);
        result
    }
}

fn read_write_brightness(id: &BrightnessId, value: Option<f32>) -> Option<f32> {
    with_physical_monitor(id, |monitor| unsafe {
        let (mut min, mut current, mut max) = (0, 0, 0);
        if GetMonitorBrightness(monitor, &mut min, &mut current, &mut max) == 0 || max <= min {
            return None;
        }
        if let Some(value) = value {
            let raw = min + ((max - min) as f32 * value).round() as u32;
            return (SetMonitorBrightness(monitor, raw) != 0).then_some(value);
        }
        Some((current.clamp(min, max) - min) as f32 / (max - min) as f32)
    })
}

pub fn brightness(id: &BrightnessId) -> Option<f32> {
    let mut states = BRIGHTNESS.lock().unwrap();
    let state = states.entry(id.clone()).or_insert_with(|| {
        let id = id.clone();
        std::thread::spawn(move || {
            let value = read_write_brightness(&id, None);
            if let Some(state) = BRIGHTNESS.lock().unwrap().get_mut(&id) {
                state.value = value;
            }
            crate::rebuild();
        });
        Brightness::default()
    });
    state.value
}

pub fn cached_brightness(id: &BrightnessId) -> Option<f32> {
    BRIGHTNESS
        .lock()
        .unwrap()
        .get(id)
        .and_then(|state| state.value)
}

pub fn set_brightness(id: &BrightnessId, value: f32) {
    let mut states = BRIGHTNESS.lock().unwrap();
    let Some(state) = states.get_mut(id) else {
        return;
    };
    let value = value.clamp(0.0, 1.0);
    state.value = Some(value);
    state.pending = Some(value);
    if state.running {
        return;
    }
    state.running = true;
    let id = id.clone();
    std::thread::spawn(move || loop {
        let next = {
            let mut states = BRIGHTNESS.lock().unwrap();
            let state = states.get_mut(&id).unwrap();
            let Some(value) = state.pending.take() else {
                state.running = false;
                break;
            };
            value
        };
        if read_write_brightness(&id, Some(next)).is_none() {
            let mut states = BRIGHTNESS.lock().unwrap();
            let state = states.get_mut(&id).unwrap();
            state.value = None;
            state.pending = None;
            state.running = false;
            drop(states);
            crate::rebuild();
            break;
        }
    });
}

pub fn same_rate(a: (u32, u32), b: (u32, u32)) -> bool {
    u64::from(a.0) * u64::from(b.1) == u64::from(b.0) * u64::from(a.1)
}

pub fn refresh_rates(display: &Display, modes: &[DEVMODEW]) -> Vec<(u32, u32)> {
    let exact = dxgi_rates(display).unwrap_or_default();
    let mut rates = exact.clone();
    for mode in modes {
        if mode.dmPelsWidth == display.mode.dmPelsWidth
            && mode.dmPelsHeight == display.mode.dmPelsHeight
            && mode.dmBitsPerPel == display.mode.dmBitsPerPel
            && mode.dmDisplayFrequency > 1
            && !exact.iter().any(|&(n, d)| {
                n / d == mode.dmDisplayFrequency || n.div_ceil(d) == mode.dmDisplayFrequency
            })
        {
            rates.push((mode.dmDisplayFrequency, 1));
        }
    }
    let current = display.path.targetInfo.refreshRate;
    if current.Numerator > 1 && current.Denominator != 0 {
        rates.push((current.Numerator, current.Denominator));
    } else if display.mode.dmDisplayFrequency > 1 {
        rates.push((display.mode.dmDisplayFrequency, 1));
    }
    rates.sort_by(|&(a, b), &(c, d)| {
        (u64::from(a) * u64::from(d)).cmp(&(u64::from(c) * u64::from(b)))
    });
    rates.dedup_by(|a, b| same_rate(*a, *b));
    rates
}

fn dxgi_rates(display: &Display) -> Option<Vec<(u32, u32)>> {
    use comum::windows::Win32::Graphics::Dxgi::{Common::*, *};
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else {
                break;
            };
            for j in 0.. {
                let Ok(output) = adapter.EnumOutputs(j) else {
                    break;
                };
                let Ok(desc) = output.GetDesc() else { continue };
                if from_w(&desc.DeviceName) != display.source {
                    continue;
                }
                let mut count = 0;
                let flags = DXGI_ENUM_MODES(0);
                output
                    .GetDisplayModeList(DXGI_FORMAT_R8G8B8A8_UNORM, flags, &mut count, None)
                    .ok()?;
                if count == 0 {
                    return None;
                }
                let mut modes = vec![DXGI_MODE_DESC::default(); count as usize];
                output
                    .GetDisplayModeList(
                        DXGI_FORMAT_R8G8B8A8_UNORM,
                        flags,
                        &mut count,
                        Some(modes.as_mut_ptr()),
                    )
                    .ok()?;
                modes.truncate(count as usize);
                return Some(
                    modes
                        .iter()
                        .filter(|m| {
                            m.Width == display.mode.dmPelsWidth
                                && m.Height == display.mode.dmPelsHeight
                        })
                        .map(|m| (m.RefreshRate.Numerator, m.RefreshRate.Denominator))
                        .filter(|&(n, d)| n > 1 && d != 0)
                        .collect(),
                );
            }
        }
        None
    }
}

fn target_matches(path: &DISPLAYCONFIG_PATH_INFO, display: &Display) -> bool {
    let a = path.targetInfo;
    let b = display.path.targetInfo;
    a.id == b.id
        && a.adapterId.HighPart == b.adapterId.HighPart
        && a.adapterId.LowPart == b.adapterId.LowPart
}

pub fn set_refresh(display: &Display, (n, d): (u32, u32)) -> bool {
    let Some((mut paths, modes)) = paths(QDC_ONLY_ACTIVE_PATHS) else {
        return false;
    };
    let Some(path) = paths.iter_mut().find(|p| target_matches(p, display)) else {
        return false;
    };
    let mut mode = display.mode;
    mode.dmFields = DM_DISPLAYFREQUENCY;
    let source = HSTRING::from(&display.source);
    let valid = unsafe {
        [n / d, n.div_ceil(d)].iter().any(|&hz| {
            mode.dmDisplayFrequency = hz;
            ChangeDisplaySettingsExW(&source, Some(&mode), None, CDS_TEST, None)
                == DISP_CHANGE_SUCCESSFUL
        })
    };
    if !valid {
        return false;
    }
    path.targetInfo.Anonymous.modeInfoIdx = u32::MAX;
    path.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
        Numerator: n,
        Denominator: d,
    };
    path.targetInfo.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_UNSPECIFIED;
    path.flags &= !BOOST_REFRESH_RATE;
    apply_paths(&paths, &modes, SET_DISPLAY_CONFIG_FLAGS(0))
}

const BOOST_REFRESH_RATE: u32 = 0x10;
const DRR_QUERY: QUERY_DISPLAY_CONFIG_FLAGS =
    QUERY_DISPLAY_CONFIG_FLAGS(QDC_ONLY_ACTIVE_PATHS.0 | QDC_VIRTUAL_REFRESH_RATE_AWARE.0);

fn apply_paths(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
    extra: SET_DISPLAY_CONFIG_FLAGS,
) -> bool {
    let flags = SDC_USE_SUPPLIED_DISPLAY_CONFIG | extra;
    unsafe {
        SetDisplayConfig(Some(paths), Some(modes), flags | SDC_VALIDATE) == 0
            && SetDisplayConfig(
                Some(paths),
                Some(modes),
                flags | SDC_APPLY | SDC_SAVE_TO_DATABASE,
            ) == 0
    }
}

fn drr_paths(
    display: &Display,
    enabled: bool,
) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    let (mut paths, modes) = paths(DRR_QUERY)?;
    let path = paths.iter_mut().find(|p| target_matches(p, display))?;
    let physical = modes
        .get(unsafe { path.targetInfo.Anonymous.modeInfoIdx } as usize)
        .filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET)
        .map(|m| unsafe { m.Anonymous.targetMode.targetVideoSignalInfo.vSyncFreq })?;
    if enabled {
        if physical.Denominator == 0
            || u64::from(physical.Numerator) < 120 * u64::from(physical.Denominator)
        {
            return None;
        }
        path.flags |= BOOST_REFRESH_RATE;
        path.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
            Numerator: physical.Numerator,
            Denominator: physical.Denominator.checked_mul(2)?,
        };
    } else {
        path.flags &= !BOOST_REFRESH_RATE;
        path.targetInfo.refreshRate = physical;
    }
    Some((paths, modes))
}

pub fn dynamic_refresh(display: &Display) -> Option<bool> {
    let (paths, _) = paths(DRR_QUERY)?;
    let path = paths.iter().find(|p| target_matches(p, display))?;
    if path.flags & BOOST_REFRESH_RATE != 0 {
        return Some(true);
    }
    let (paths, modes) = drr_paths(display, true)?;
    let flags = SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_VIRTUAL_REFRESH_RATE_AWARE | SDC_VALIDATE;
    (unsafe { SetDisplayConfig(Some(&paths), Some(&modes), flags) } == 0).then_some(false)
}

pub fn set_dynamic_refresh(display: &Display, enabled: bool) -> bool {
    let Some((paths, modes)) = drr_paths(display, enabled) else {
        return false;
    };
    let mode = display.mode;
    if unsafe {
        ChangeDisplaySettingsExW(
            &HSTRING::from(&display.source),
            Some(&mode),
            None,
            CDS_TEST,
            None,
        )
    } != DISP_CHANGE_SUCCESSFUL
    {
        return false;
    }
    apply_paths(&paths, &modes, SDC_VIRTUAL_REFRESH_RATE_AWARE)
}
