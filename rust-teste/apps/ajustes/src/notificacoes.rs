//! Notificações: os valores do Windows em HKCU, a lista de aplicativos e as
//! páginas de cada aplicativo. O visual continua o do Ajustes do macOS; o que
//! é do Windows (sons, tela de bloqueio, Não Incomodar, prioridade) fica
//! ligado nas mesmas chaves que o Windows usa, para os dois lados verem a
//! mesma coisa.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

use comum::windows::core::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Storage::Packaging::Appx::GetPackagesByPackageFamily;
use comum::windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::UI::Shell::*;
use comum::*;

use super::flag;
use crate::modelo::*;
use crate::paginas::*;
use crate::{push_raw, rebuild, text, text_raw, tile};

pub const APPS_TITLE: &str = "Notificações por Aplicativo";

const SETTINGS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";
const QUIET: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\QuietHours";

fn dword(key: &str, name: &str, def: u32) -> u32 {
    let (k, n) = (wz(key), wz(name));
    let mut v = def;
    let mut cb = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            pc(&k),
            pc(&n),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut cb),
        );
    }
    v
}

fn qword(key: &str, name: &str, def: u64) -> u64 {
    let (k, n) = (wz(key), wz(name));
    let mut v = def;
    let mut cb = 8u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            pc(&k),
            pc(&n),
            RRF_RT_REG_QWORD,
            None,
            Some(&mut v as *mut u64 as *mut c_void),
            Some(&mut cb),
        );
    }
    v
}

fn sz(key: &str, name: &str) -> String {
    let (k, n) = (wz(key), wz(name));
    let mut cb = 0;
    unsafe {
        let read = |data, size| {
            RegGetValueW(
                HKEY_CURRENT_USER,
                pc(&k),
                pc(&n),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                None,
                data,
                Some(size),
            )
        };
        if read(None, &mut cb).is_err() || cb == 0 {
            return String::new();
        }
        let mut b = vec![0u16; (cb as usize).div_ceil(2)];
        if read(Some(b.as_mut_ptr().cast()), &mut cb).is_err() {
            return String::new();
        }
        from_w(&b)
    }
}

fn set_dword(key: &str, name: &str, v: u32) {
    let (k, n) = (wz(key), wz(name));
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            pc(&k),
            pc(&n),
            REG_DWORD.0,
            Some(&v as *const u32 as *const c_void),
            4,
        );
    }
}

fn set_sz(key: &str, name: &str, v: &str) {
    let (k, n, d) = (wz(key), wz(name), wz(v));
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            pc(&k),
            pc(&n),
            REG_SZ.0,
            Some(d.as_ptr() as *const c_void),
            (d.len() * 2) as u32,
        );
    }
}

fn del(key: &str, name: &str) {
    let (k, n) = (wz(key), wz(name));
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, pc(&k), pc(&n));
    }
}

fn exists(key: &str, name: &str) -> bool {
    let (k, n) = (wz(key), wz(name));
    let mut b = [0u16; 2];
    let mut cb = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            pc(&k),
            pc(&n),
            RRF_RT_REG_SZ,
            None,
            Some(b.as_mut_ptr() as *mut c_void),
            Some(&mut cb),
        )
        .is_ok()
    }
}

// ---- valores globais que o painel divide com o Windows
pub fn global_bool(name: &str, def: bool) -> bool {
    dword(SETTINGS, name, def as u32) != 0
}

pub fn set_global_bool(name: &str, on: bool) {
    set_dword(SETTINGS, name, on as u32);
}

pub fn dnd_on() -> bool {
    if dword(SETTINGS, "NOC_GLOBAL_SETTING_TOASTS_ENABLED", 1) == 0 {
        return true;
    }
    dword(QUIET, "QuietHoursServiceState", 0) == 2
}

pub fn set_dnd(on: bool) {
    set_dword(SETTINGS, "NOC_GLOBAL_SETTING_TOASTS_ENABLED", (!on) as u32);
    set_dword(QUIET, "QuietHoursServiceState", if on { 2 } else { 0 });
}

// ---- aplicativos
fn app_key(id: &str) -> String {
    format!("{SETTINGS}\\{id}")
}

pub fn app_enabled(id: &str) -> bool {
    dword(&app_key(id), "Enabled", 1) != 0
}

fn set_app_enabled(id: &str, on: bool) {
    set_dword(&app_key(id), "Enabled", on as u32);
}

fn app_bool(id: &str, name: &str, def: bool) -> bool {
    dword(&app_key(id), name, def as u32) != 0
}

fn set_app_bool(id: &str, name: &str, on: bool) {
    set_dword(&app_key(id), name, on as u32);
}

fn app_sound(id: &str) -> bool {
    !exists(&app_key(id), "SoundFile")
}

fn set_app_sound(id: &str, on: bool) {
    let key = app_key(id);
    if on {
        del(&key, "SoundFile");
    } else {
        set_sz(&key, "SoundFile", "");
    }
}

fn app_priority(id: &str) -> i32 {
    match dword(&app_key(id), "Rank", 0) {
        99.. => 2,
        1..=98 => 1,
        _ => 0,
    }
}

fn set_app_priority(id: &str, p: i32) {
    let key = app_key(id);
    match p {
        0 => del(&key, "Rank"),
        1 => set_dword(&key, "Rank", 1),
        _ => set_dword(&key, "Rank", 99),
    }
}

fn is_guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| {
            if i == 8 || i == 13 || i == 18 || i == 23 {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

fn is_braced_guid(s: &str) -> bool {
    match (s.strip_prefix('{'), s.strip_suffix('}')) {
        (Some(_), Some(_)) if s.len() == 38 => is_guid(&s[1..s.len() - 1]),
        _ => false,
    }
}

fn keep(id: &str) -> bool {
    let l = id.to_ascii_lowercase();
    !id.is_empty()
        && !l.starts_with("notifyicongeneratedaumid_")
        && !l.starts_with("windows.systemtoast.")
        && !l.starts_with("microsoft.windows.shellexperiencehost")
        && !l.starts_with("windows.actioncenter.")
        && !l.starts_with("windows.defender.")
        && !l.contains("toasthandler")
        && !l.ends_with(".toasts")
        && !is_guid(id)
        && !is_braced_guid(id)
}

fn app_ids() -> Vec<String> {
    let k = wz(SETTINGS);
    let mut h = HKEY::default();
    let mut out = Vec::new();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&k), 0, KEY_READ, &mut h).is_err() {
            return out;
        }
        let mut i = 0u32;
        loop {
            let mut nome = [0u16; 512];
            let mut n = nome.len() as u32;
            if RegEnumKeyExW(
                h,
                i,
                PWSTR(nome.as_mut_ptr()),
                &mut n,
                None,
                PWSTR::null(),
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let id = String::from_utf16_lossy(&nome[..n as usize]);
            if keep(&id) {
                out.push(id);
            }
            i += 1;
        }
        let _ = RegCloseKey(h);
    }
    out
}

pub fn app_count() -> usize {
    app_ids().len()
}

fn last_added(id: &str) -> u64 {
    qword(&app_key(id), "LastNotificationAddedTime", 0)
}

// ---- nomes: os IDs do registro não são nomes de verdade
fn generico(n: &str) -> bool {
    matches!(
        n.trim().to_ascii_lowercase().as_str(),
        "" | "app"
            | "apps"
            | "application"
            | "app id"
            | "appid"
            | "id"
            | "client"
            | "desktop"
            | "main"
            | "gui"
            | "exe"
            | "win"
            | "windows"
            | "helper"
            | "service"
            | "settings"
            | "host"
            | "launcher"
            | "update"
            | "setup"
            | "installer"
            | "toast"
            | "notifications"
            | "notification"
            | "unknown"
            | "program"
    )
}

fn alias(id: &str) -> Option<&'static str> {
    let l = id.to_ascii_lowercase();
    let has = |s: &str| l.contains(s);
    // Phone Link espelha os aplicativos do celular; o item pode não existir no shell
    if has("yourphonemessages") {
        return Some("Phone Link Messages");
    }
    if has("newphototoast") && has("crossdevice") {
        return Some("Phone Link Photos");
    }
    if has("chatgpt") {
        return Some("ChatGPT");
    }
    if has("skydrive") {
        return Some("OneDrive");
    }
    if has("windows.explorer") {
        return Some("File Explorer");
    }
    if has("yourphonecalling") || has("yourphonedevicestatus") {
        return Some("Phone Link");
    }
    if has("yourphone") && !has("yourphonenotifications") {
        return Some("Phone Link");
    }
    // aplicativos espelhados pelo Phone Link (o shell não tem o item)
    if has("app.morphe.android.youtube") {
        return Some("YouTube (Morphe)");
    }
    if has("app.morphe.manager") {
        return Some("Morphe");
    }
    if has("com.instagram.android") {
        return Some("Instagram");
    }
    if has("com.google.android.youtube") {
        return Some("YouTube");
    }
    if has("com.google.android.gms") {
        return Some("Google Play Services");
    }
    if has("com.twitter.android") {
        return Some("X");
    }
    if has("com.vkontakte.android") {
        return Some("VK");
    }
    if has("com.valvesoftware.android.steam.community") {
        return Some("Steam");
    }
    if has("com.zhiliaoapp.musically") {
        return Some("TikTok");
    }
    if has("ru.ozon.app.android") {
        return Some("Ozon");
    }
    if has("ru.oneme.app") {
        return Some("MAX");
    }
    if has("com.samsung.android.app.routines") {
        return Some("Samsung Routines");
    }
    if has("fork.risin42.nagramx") {
        return Some("NagramX");
    }
    if has("logo.com.mbanking") {
        return Some("MBanking");
    }
    if has("com.microsoft.appmanager") {
        return Some("Phone Link");
    }
    if has("discordcanary") {
        return Some("Discord Canary");
    }
    if has("discorddevelopment") {
        return Some("Discord Development");
    }
    if has("discord") {
        return Some("Discord");
    }
    if has("capcut") {
        return Some("CapCut");
    }
    if has("opencode") {
        return Some("OpenCode");
    }
    if has("anysphere.cursor") || l == "cursor" {
        return Some("Cursor");
    }
    if has("nvapp") || has("nvidia") {
        return Some("NVIDIA App");
    }
    if has("calibre") {
        return Some("Calibre");
    }
    if has("ayugram") {
        return Some("AyuGram");
    }
    if has("reg_organizer") || has("regorganizer") {
        return Some("Reg Organizer");
    }
    if has("filezilla") {
        return Some("FileZilla");
    }
    if has("docker") {
        return Some("Docker Desktop");
    }
    if l.starts_with("claude") {
        return Some("Claude");
    }
    if has("windowsterminal") {
        return Some("Windows Terminal");
    }
    if has("windowspowershell") || l == "powershell" {
        return Some("PowerShell");
    }
    if has("windowscalculator") {
        return Some("Calculator");
    }
    if has("windows.photos") {
        return Some("Photos");
    }
    if has("windowsstore") {
        return Some("Microsoft Store");
    }
    if has("windowscamera") {
        return Some("Camera");
    }
    if has("windowsnotepad") {
        return Some("Notepad");
    }
    if has("windowspaint") {
        return Some("Paint");
    }
    if has("windowssettings") || has("immersivecontrolpanel") {
        return Some("Windows Settings");
    }
    if has("outlook") {
        return Some("Outlook");
    }
    if has("teams") {
        return Some("Microsoft Teams");
    }
    if has("firefox") {
        return Some("Firefox");
    }
    if has("thunderbird") {
        return Some("Thunderbird");
    }
    if has("spotify") {
        return Some("Spotify");
    }
    if has("whatsapp") {
        return Some("WhatsApp");
    }
    if has("telegram") {
        return Some("Telegram");
    }
    if has("slack") {
        return Some("Slack");
    }
    if has("epicgames") {
        return Some("Epic Games");
    }
    if has("steam") {
        return Some("Steam");
    }
    if has("msedge") || has("microsoft.edge") {
        return Some("Microsoft Edge");
    }
    if l == "chrome" || has("google.chrome") || has("googlechrome") {
        return Some("Google Chrome");
    }
    None
}

/// token que parece hash de família de pacote / GUID
fn hash_like(t: &str) -> bool {
    let tl = t.to_ascii_lowercase();
    let hex = tl.len() >= 4 && tl.chars().all(|c| c.is_ascii_hexdigit());
    let sem_vogal = tl.len() >= 8 && !tl.chars().any(|c| "aeiou".contains(c));
    let caps = t.len() >= 8
        && t.chars().all(|c| c.is_ascii_alphanumeric())
        && !t.chars().any(|c| c.is_ascii_lowercase());
    hex || sem_vogal || caps
}

fn humanize(id: &str) -> String {
    let id = id.trim();
    let lower = id.to_ascii_lowercase();
    let base = lower
        .strip_suffix(".exe")
        .map_or(id, |exe| &id[..exe.len()]);
    let (family, entry) = base.split_once('!').unwrap_or((base, ""));
    // A package publisher ID belongs to the family, never to the app name.
    let package = family.rsplit_once('_').map_or(family, |(name, tail)| {
        if tail.len() == 13 && tail.bytes().all(|c| c.is_ascii_alphanumeric()) {
            name
        } else {
            family
        }
    });
    let candidate = [entry, package].into_iter().find_map(|part| {
        let part = part.rsplit(['\\', '/']).next()?;
        part.rsplit(['.', '_', '-', ':'])
            .map(str::trim)
            .find(|token| {
                !generico(token) && !hash_like(token) && !token.bytes().all(|c| c.is_ascii_digit())
            })
    });
    candidate.unwrap_or_default().into()
}

fn indirect_string(source: &str) -> Option<String> {
    let mut buffer = [0u16; 1024];
    unsafe { SHLoadIndirectString(pc(&wz(source)), &mut buffer, None).ok()? };
    Some(from_w(&buffer))
}

fn package_resource(id: &str, value: &str) -> Option<String> {
    let family = wz(id.split('!').next()?);
    let mut count = 0;
    let mut size = 0;
    let resource = value.get("ms-resource:".len()..)?;
    let uri = if resource.starts_with("//") {
        value.to_string()
    } else {
        let path = resource.trim_start_matches('/');
        if path.contains('/') {
            format!("ms-resource:///{path}")
        } else {
            format!("ms-resource:///resources/{path}")
        }
    };
    unsafe {
        let _ = GetPackagesByPackageFamily(pc(&family), &mut count, None, &mut size, PWSTR::null());
        if count == 0 || size == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buffer = vec![0u16; size as usize];
        GetPackagesByPackageFamily(
            pc(&family),
            &mut count,
            Some(names.as_mut_ptr()),
            &mut size,
            PWSTR(buffer.as_mut_ptr()),
        )
        .ok()
        .ok()?;
        names[..count as usize].iter().find_map(|name| {
            let full_name = from_w(name.as_wide());
            indirect_string(&format!("@{{{full_name}?{uri}}}"))
        })
    }
}

/// DisplayName gravado na própria chave do aviso (pode ser um recurso "@…").
fn app_display_name(id: &str) -> Option<String> {
    let value = sz(&app_key(id), "DisplayName");
    let value = value.trim();
    let resource = value.strip_prefix('@').unwrap_or(value);
    if resource.to_ascii_lowercase().starts_with("ms-resource:") {
        package_resource(id, resource)
    } else if value.starts_with('@') {
        indirect_string(value)
    } else {
        Some(value.to_string())
    }
}

fn apps_folder_item(id: &str) -> Option<IShellItem> {
    unsafe {
        SHCreateItemFromParsingName(pc(&wz(&format!("shell:AppsFolder\\{id}"))), None)
            .or_else(|_| {
                SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, pc(&wz(id)))
            })
            .ok()
    }
}

fn shell_display_name(item: &IShellItem) -> Option<String> {
    unsafe {
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let text = from_w(name.as_wide());
        CoTaskMemFree(Some(name.0.cast()));
        Some(text)
    }
}

fn usable_name(name: &str, id: &str) -> bool {
    let name = name.trim();
    let family = id.split('!').next().unwrap_or(id);
    let is_publisher = family
        .rsplit_once('_')
        .is_some_and(|(_, tail)| tail.len() == 13 && name.eq_ignore_ascii_case(tail));
    let is_settings = name.eq_ignore_ascii_case("Settings")
        && id
            .to_ascii_lowercase()
            .starts_with("windows.immersivecontrolpanel");
    is_settings
        || (!generico(name)
            && !name.to_ascii_lowercase().ends_with(".appid")
            && !is_publisher
            && !is_guid(name)
            && !is_braced_guid(name)
            && !(name.len() >= 4 && name.bytes().all(|c| c.is_ascii_hexdigit()))
            && !(name.eq_ignore_ascii_case(id) && id.contains(['!', '.', '\\'])))
}

fn resolve_name(id: &str, registered: Option<String>, item: Option<&IShellItem>) -> String {
    registered
        .filter(|name| usable_name(name, id))
        .or_else(|| {
            item.and_then(shell_display_name)
                .filter(|name| usable_name(name, id))
        })
        .or_else(|| alias(id).map(str::to_string))
        .unwrap_or_else(|| humanize(id))
}

fn sender_label(id: &str, name: &str) -> String {
    let linked = id.to_ascii_lowercase().contains("!yourphonenotifications_");
    let unknown;
    let name = if name.is_empty() {
        unknown = tr_pick("Aplicativo desconhecido", "Unknown app");
        &unknown
    } else {
        name
    };
    if !linked {
        return name.to_string();
    }
    let suffix = tr_pick("via Vincular ao Celular", "via Phone Link");
    let already_linked = [
        suffix.as_str(),
        "via Phone Link",
        "via Vincular ao Celular",
        "через Связь с телефоном",
    ]
    .iter()
    .any(|suffix| name.ends_with(&format!(" ({suffix})")));
    if !already_linked {
        format!("{name} ({suffix})")
    } else {
        name.to_string()
    }
}

// Shell and registry I/O run on the worker. Only the UI creates Direct2D bitmaps.
type Pixels = (u32, u32, Vec<u8>);

#[derive(Default)]
struct SenderCache {
    names: HashMap<String, String>,
    pixels: HashMap<String, Option<Arc<Pixels>>>,
    pending: HashSet<String>,
}

static SENDERS: LazyLock<Mutex<SenderCache>> = LazyLock::new(Default::default);
static ICONES: Global<Option<HashMap<String, (ID2D1RenderTarget, Option<ID2D1Bitmap>)>>> =
    Global::new(None);

fn icon_uri_path(id: &str) -> Option<String> {
    let value = sz(&app_key(id), "IconUri");
    let value = value.trim().trim_matches('"');
    let path = if value
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
    {
        unsafe {
            let mut path = PWSTR::null();
            PathCreateFromUrlAlloc(pc(&wz(value)), &mut path, 0).ok()?;
            let result = from_w(path.as_wide());
            CoTaskMemFree(Some(path.0.cast()));
            result
        }
    } else {
        value.to_string()
    };
    let file = std::path::Path::new(&path);
    let extension = file.extension()?.to_str()?.to_ascii_lowercase();
    (file.is_absolute()
        && matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "ico")
        && file.is_file())
    .then_some(path)
}

fn load_icon_pixels(id: &str, item: Option<&IShellItem>) -> Option<Pixels> {
    if let Some(pixels) = icon_uri_path(id).and_then(|path| crate::decode_image_pixels(&path, 48)) {
        return Some(pixels);
    }
    let flags = SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK;
    item.and_then(|item| item.cast::<IShellItemImageFactory>().ok())
        .and_then(|factory| shell_image_pixels(&factory, 48, flags))
        .and_then(visible_pixels)
        .or_else(|| {
            let path = exe_path(id)?;
            shell_thumbnail(&path, 48, flags).and_then(visible_pixels)
        })
}

fn visible_pixels((w, h, mut pixels): Pixels) -> Option<Pixels> {
    if pixels.iter().all(|&component| component == 0) {
        return None;
    }
    if !pixels.iter().skip(3).step_by(4).any(|&alpha| alpha != 0) {
        pixels
            .iter_mut()
            .skip(3)
            .step_by(4)
            .for_each(|alpha| *alpha = 255);
    }
    Some((w, h, pixels))
}

fn exe_path(id: &str) -> Option<String> {
    if !id.to_ascii_lowercase().ends_with(".exe") {
        return None;
    }
    // Some sender IDs encode a full path with dots replacing separators.
    let path = std::path::Path::new(id);
    if path.is_file() {
        return Some(
            path.canonicalize()
                .ok()?
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .into(),
        );
    }
    if !id
        .as_bytes()
        .get(1..3)
        .is_some_and(|prefix| prefix == b":.")
    {
        return None;
    }
    let parts: Vec<_> = id.split('.').collect();
    (1..parts.len()).rev().find_map(|i| {
        let candidate = format!("{}\\{}", parts[..i].join("\\"), parts[i..].join("."));
        std::path::Path::new(&candidate)
            .is_file()
            .then_some(candidate)
    })
}

fn prefetch_senders(ids: &[String]) {
    let mut cache = SENDERS.lock().unwrap();
    let SenderCache { names, pending, .. } = &mut *cache;
    let batch: Vec<_> = ids
        .iter()
        .filter(|id| !names.contains_key(*id) && pending.insert((*id).clone()))
        .cloned()
        .collect();
    drop(cache);
    if batch.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let com =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let items: Vec<_> = batch
            .iter()
            .map(|id| {
                let registered = app_display_name(id);
                let item = com.is_ok().then(|| apps_folder_item(id)).flatten();
                let name = resolve_name(id, registered, item.as_ref());
                (id, name, item)
            })
            .collect();
        {
            let mut cache = SENDERS.lock().unwrap();
            cache.names.extend(
                items
                    .iter()
                    .map(|(id, name, _)| ((*id).clone(), name.clone())),
            );
        }
        crate::na_interface(Box::new(|| crate::refresh_page(APPS_TITLE)));
        for (id, _, item) in items {
            let pixels = load_icon_pixels(id, item.as_ref()).map(Arc::new);
            let mut cache = SENDERS.lock().unwrap();
            cache.pixels.insert(id.clone(), pixels);
            cache.pending.remove(id);
        }
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        crate::na_interface(Box::new(crate::invalidate));
    });
}

fn icon_bitmap(c: &Ctx, id: &str) -> Option<ID2D1Bitmap> {
    let mapa = ICONES.get().get_or_insert_with(HashMap::new);
    if let Some((rt, b)) = mapa.get(id) {
        if rt == &c.rt {
            return b.clone();
        }
    }
    let pixels = SENDERS.lock().unwrap().pixels.get(id).cloned()?;
    let b = pixels.and_then(|pixels| {
        let (w, h, px) = pixels.as_ref();
        unsafe { bitmap_bgra(&c.rt, *w, *h, px) }
    });
    mapa.insert(id.to_string(), (c.rt.clone(), b.clone()));
    b
}

fn app_icon(id: String) -> FDraw {
    Rc::new(move |c: &Ctx, r: RectF| match icon_bitmap(c, &id) {
        Some(b) => unsafe {
            c.rt.DrawBitmap(
                &b,
                Some(&r),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        },
        None => {
            if SENDERS.lock().unwrap().pixels.contains_key(&id) {
                tile(c, r, 0xEA8F, C_RED, "");
            }
        }
    })
}

// ---- desenho da linha do aplicativo (ícone, nome, estado, chave e seta)
fn draw_switch(c: &Ctx, r: RectF, on: bool, enabled: bool) {
    unsafe {
        let (tw, th) = (34.0, 18.0);
        let x = r.right - 72.0;
        let y = (r.top + r.bottom) / 2.0 - th / 2.0;
        let off = if c.dark {
            col(1.0, 1.0, 1.0, 0.18)
        } else {
            col(0.0, 0.0, 0.0, 0.10)
        };
        let mut cl = if on { c.accent } else { off };
        if !enabled {
            cl.a *= 0.5;
        }
        fill_rr(c, rf(x, y, x + tw, y + th), th / 2.0, cl);
        let kx = if on { x + tw - 16.0 } else { x + 2.0 };
        let k = rf(kx, y + 2.0, kx + 14.0, y + th - 2.0);
        fill_rr(
            c,
            rf(k.left, k.top + 0.6, k.right, k.bottom + 0.6),
            7.0,
            col(0.0, 0.0, 0.0, 0.16),
        );
        fill_rr(
            c,
            k,
            7.0,
            col(1.0, 1.0, 1.0, if enabled { 1.0 } else { 0.7 }),
        );
    }
}

fn app_row(id: String, name: String, status: String, enabled: bool, on: bool) -> Row {
    let icon = app_icon(id.clone());
    let nome = name.clone();
    let mut r = custom(56.0, move |c: &Ctx, rr: RectF| {
        icon(
            c,
            rf(rr.left + 10.0, rr.top + 10.0, rr.left + 46.0, rr.top + 46.0),
        );
        text_raw(
            c,
            &nome,
            rf(rr.left + 56.0, rr.top + 7.0, rr.right - 82.0, rr.top + 29.0),
            &c.body,
            c.text,
        );
        text(
            c,
            &status,
            rf(
                rr.left + 56.0,
                rr.top + 28.0,
                rr.right - 82.0,
                rr.bottom - 4.0,
            ),
            &c.note,
            c.text2,
        );
        draw_switch(c, rr, on, enabled);
        text(
            c,
            &g1(0xE76C),
            rf(rr.right - 28.0, rr.top, rr.right - 8.0, rr.bottom),
            &c.glyph_small,
            c.text3,
        );
    });
    let id_click = id.clone();
    r = on_click_at(r, move |p, rr| {
        if p.x >= rr.right - 74.0 && p.x <= rr.right - 34.0 {
            set_app_enabled(&id_click, !app_enabled(&id_click));
            rebuild();
        } else {
            let id_open = id_click.clone();
            let titulo = name.clone();
            push_raw(&titulo, Rc::new(move || app_page(id_open.clone())));
        }
    });
    r
}

fn status(id: &str) -> &'static str {
    if !app_enabled(id) {
        return "Desativado";
    }
    let banner = app_bool(id, "ShowBanner", true);
    let centro = app_bool(id, "ShowInActionCenter", true);
    match (banner, centro) {
        (true, true) => "Banners e Central de Notificações",
        (false, true) => "Somente na Central",
        (true, false) => "Somente banners",
        (false, false) => "Oculto",
    }
}

// ---- páginas
pub fn apps() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![popup_v(
        "Ordenar por",
        vec!["Recentes".into(), "Nome".into()],
        || *ORDEM.get(),
        |i| *ORDEM.get() = i.clamp(0, 1),
    )]));
    let ids = app_ids();
    prefetch_senders(&ids);
    let mut lista: Vec<_> = {
        let cache = SENDERS.lock().unwrap();
        ids.iter()
            .filter_map(|id| cache.names.get(id).map(|name| (id, name.clone())))
            .collect()
    };
    if *ORDEM.get() == 1 {
        lista.sort_by_cached_key(|(id, name)| sender_label(id, name).to_lowercase());
    } else {
        lista.sort_by_cached_key(|(id, _)| std::cmp::Reverse(last_added(id)));
    }
    let mut rows = Vec::new();
    let mut vistos = HashSet::new();
    for (id, raw_name) in lista {
        let name = sender_label(id, &raw_name);
        // Dois AUMIDs para o mesmo app (ex.: Comet e Comet.H6G6...) não se repetem.
        if !raw_name.is_empty() && !vistos.insert(name.to_lowercase()) {
            continue;
        }
        let habilitado = app_enabled(id);
        rows.push(app_row(
            id.clone(),
            name,
            status(id).into(),
            habilitado,
            habilitado,
        ));
    }
    if ids.is_empty() {
        rows.push(value_s("Nenhum aplicativo", ""));
    } else if rows.is_empty() {
        rows.push(note(&tr_pick("Carregando aplicativos…", "Loading apps…")));
    }
    p.groups.push(g(
        rows,
        "Notificações dos Aplicativos",
        "Toque em um aplicativo para ajustar banners, som e prioridade.",
    ));
    p.groups
        .push(plain(buttons(vec![("Atualizar", f0(rebuild))])));
    p
}

static ORDEM: Global<i32> = Global::new(0);

pub fn app_page(id: String) -> Page {
    let enabled = app_enabled(&id);
    let mut p = Page::default();
    let mut notif = vec![toggle(
        "Permitir notificações",
        {
            let id = id.clone();
            move || app_enabled(&id)
        },
        {
            let id = id.clone();
            move |on| set_app_enabled(&id, on)
        },
        "",
    )];
    let mut banners = toggle(
        "Mostrar banners",
        {
            let id = id.clone();
            move || app_bool(&id, "ShowBanner", true)
        },
        {
            let id = id.clone();
            move |on| set_app_bool(&id, "ShowBanner", on)
        },
        "",
    );
    let mut centro = toggle(
        "Mostrar na Central de Notificações",
        {
            let id = id.clone();
            move || app_bool(&id, "ShowInActionCenter", true)
        },
        {
            let id = id.clone();
            move |on| set_app_bool(&id, "ShowInActionCenter", on)
        },
        "",
    );
    let mut som = toggle(
        "Reproduzir som",
        {
            let id = id.clone();
            move || app_sound(&id)
        },
        {
            let id = id.clone();
            move |on| set_app_sound(&id, on)
        },
        "",
    );
    banners.enabled = enabled;
    centro.enabled = enabled;
    som.enabled = enabled;
    notif.push(banners);
    notif.push(centro);
    notif.push(som);
    p.groups.push(g(notif, "Notificações", ""));

    let mut prioridade = popup(
        "Prioridade das notificações",
        &["Normal", "Alta", "Máxima"],
        {
            let id = id.clone();
            move || app_priority(&id)
        },
        {
            let id = id.clone();
            move |i| set_app_priority(&id, i)
        },
    );
    prioridade.enabled = enabled;
    p.groups.push(g(
        vec![
            prioridade,
            note("A prioridade máxima só pode ser usada por um aplicativo por vez."),
        ],
        "Prioridade",
        "",
    ));
    p.groups.push(g0(vec![uri(
        "Abrir ajustes de notificação do Windows",
        "ms-settings:notifications",
        0,
        0,
    )]));
    p
}

pub fn regras() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![
        flag("Quando a tela está duplicada", "dnd_duplicar", "0", ""),
        flag("Ao jogar", "dnd_jogo", "0", ""),
        flag("Em tela cheia", "dnd_tela_cheia", "0", ""),
    ]));
    p.groups.push(plain(note(
        "As regras automáticas ligam o Não Incomodar sozinhas quando a condição acontece.",
    )));
    p.groups.push(g0(vec![uri(
        "Abrir ajustes de notificação do Windows",
        "ms-settings:notifications",
        0,
        0,
    )]));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_rejects_sender_identifiers() {
        let cases = [
            ("OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!AppID", "2p2nqsd0c76g0", "ChatGPT"),
            ("Docker.DockerForWindows.Settings", "Settings", "Docker Desktop"),
            ("FileZilla.Client.AppID", "App ID", "FileZilla"),
            ("Microsoft.YourPhone_8wekyb3d8bbwe!YourPhoneMessages_b17af593-b8d6-4c09-b0dc-c5c1d5c8342a", "B0dc", "Phone Link Messages"),
        ];
        for (id, garbage, expected) in cases {
            assert!(!usable_name(garbage, id));
            assert_eq!(resolve_name(id, Some(garbage.into()), None), expected);
        }
        assert_eq!(humanize("Vendor.Acme_8wekyb3d8bbwe!AppID"), "Acme");
        assert!(usable_name(
            "Dia",
            "TheBrowserCompany.Dia_ttt1ap7aakyb4!Dia"
        ));
    }

    #[test]
    fn russian_sender_labels_keep_app_names_verbatim() {
        let original = idioma::current();
        idioma::set(idioma::RU);
        let translated = crate::localized("Dia");
        let raw = crate::localized(&format!("{}Dia", crate::RAW_TITLE));
        let linked = sender_label(
            "Microsoft.YourPhone_8wekyb3d8bbwe!YourPhoneNotifications_app.morphe.android.youtube",
            "YouTube (Morphe)",
        );
        idioma::set(original);
        assert_eq!(translated, "День");
        assert_eq!(raw, "Dia");
        assert_eq!(linked, "YouTube (Morphe) (через Связь с телефоном)");
    }
}
