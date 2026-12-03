use crate::displays::changed;
use crate::modelo::*;
use crate::paginas::*;
use crate::{ask_text, rebuild, window};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use comum::windows::Win32::System::{Com::*, Registry::*};
use comum::windows::Win32::UI::Shell::*;
use comum::*;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use win_nightlight_lib::{ColorTemperature, Nightlight, Schedule, ScheduleMode, TimeOfDay};

const DESKTOP: &str = r"Control Panel\Desktop";
const GPU: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

fn dword(key: &str, name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    unsafe {
        (RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        ) == ERROR_SUCCESS)
            .then_some(value)
    }
}

fn write(key: &str, name: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> bool {
    unsafe {
        let mut handle = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut handle,
            None,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let status = RegSetValueExW(handle, &HSTRING::from(name), 0, kind, Some(bytes));
        let _ = RegCloseKey(handle);
        status == ERROR_SUCCESS
    }
}

pub(super) fn hdr_video_streaming() -> Option<bool> {
    dword(
        r"Software\Microsoft\Windows\CurrentVersion\VideoSettings",
        "EnableHDRForPlayback",
    )
    .map(|enabled| enabled != 0)
}
pub(super) fn custom_dpi() -> Option<u32> {
    (dword(DESKTOP, "Win8DpiScaling") == Some(1))
        .then(|| dword(DESKTOP, "LogPixels"))
        .flatten()
        .filter(|dpi| (96..=480).contains(dpi))
}

pub(super) fn set_custom_dpi(percent: Option<u32>) -> bool {
    let previous = dword(DESKTOP, "LogPixels");
    if let Some(percent) = percent {
        let dpi = (percent * 96 + 50) / 100;
        if !write(DESKTOP, "LogPixels", REG_DWORD, &dpi.to_le_bytes()) {
            return false;
        }
    }
    let enabled = u32::from(percent.is_some());
    if write(DESKTOP, "Win8DpiScaling", REG_DWORD, &enabled.to_le_bytes()) {
        return true;
    }
    if percent.is_some() {
        if let Some(dpi) = previous {
            write(DESKTOP, "LogPixels", REG_DWORD, &dpi.to_le_bytes());
        } else {
            unsafe {
                let _ =
                    RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(DESKTOP), w!("LogPixels"));
            }
        }
    }
    false
}

fn pref(name: &str) -> Option<String> {
    let path = HSTRING::from(GPU);
    let name = HSTRING::from(name);
    let mut size = 0;
    unsafe {
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &path,
            &name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
            return Some(String::new());
        }
        if status != ERROR_SUCCESS || size > 1_048_576 {
            return None;
        }
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &path,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        );
        (status == ERROR_SUCCESS).then(|| from_w(&data))
    }
}

fn field(text: &str, key: &str) -> Option<i32> {
    text.split(';')
        .filter_map(|s| s.split_once('='))
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, v)| v.parse().ok())
}

fn set_field(name: &str, key: &str, value: i32) -> bool {
    let Some(old) = pref(name) else { return false };
    let mut new = String::new();
    for entry in old.split(';').filter(|s| !s.is_empty()) {
        if entry
            .split_once('=')
            .is_some_and(|(k, _)| k.eq_ignore_ascii_case(key))
        {
            continue;
        }
        new.push_str(entry);
        new.push(';');
    }
    new.push_str(&format!("{key}={value};"));
    let wide: Vec<_> = new
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    write(GPU, name, REG_SZ, &wide)
}

fn registered_apps() -> Vec<String> {
    let mut result = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(GPU),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return result;
        }
        let mut buf = vec![0u16; 16384];
        for i in 0.. {
            let mut size = buf.len() as u32;
            let mut kind = 0;
            let status = RegEnumValueW(
                key,
                i,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
                None,
                Some(&mut kind),
                None,
                None,
            );
            if status != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(&buf[..size as usize]);
            if kind == REG_SZ.0
                && !name.is_empty()
                && !name.eq_ignore_ascii_case("DirectXUserGlobalSettings")
            {
                result.push(name);
            }
        }
        let _ = RegCloseKey(key);
    }
    result.sort_by_cached_key(|path| app_name(path).to_lowercase());
    result
}

fn app_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_owned()
}

fn pick_exe() -> Option<String> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)
            .ok()?;
        let title = HSTRING::from(tr("Adicionar aplicativo…"));
        dialog.SetTitle(&title).ok()?;
        let filter = comum::windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC {
            pszName: w!("*.exe"),
            pszSpec: w!("*.exe"),
        };
        dialog.SetFileTypes(&[filter]).ok()?;
        dialog.Show(window()).ok()?;
        let path = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let result = from_w(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Path::new(&result)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            .then_some(result)
    }
}

pub(super) fn graphics() -> Page {
    const GLOBAL: &str = "DirectXUserGlobalSettings";
    let global = pref(GLOBAL).unwrap_or_default();
    let auto_hdr = field(&global, "AutoHDREnable").unwrap_or(0) == 1;
    let windowed = field(&global, "SwapEffectUpgradeEnable").unwrap_or(1) == 1;
    let mut p = Page::default();
    p.groups.push(g0(vec![
        toggle(
            "HDR automático",
            move || auto_hdr,
            |v| changed(set_field(GLOBAL, "AutoHDREnable", i32::from(v))),
            "",
        ),
        toggle(
            "Otimizações para jogos em janela",
            move || windowed,
            |v| changed(set_field(GLOBAL, "SwapEffectUpgradeEnable", i32::from(v))),
            "",
        ),
    ]));
    let mut rows = vec![link(
        "Adicionar aplicativo…",
        || {
            if let Some(path) = pick_exe() {
                if field(&pref(&path).unwrap_or_default(), "GpuPreference").is_none() {
                    changed(set_field(&path, "GpuPreference", 0));
                } else {
                    rebuild();
                }
            }
        },
        0,
        0,
    )];
    for path in registered_apps() {
        let name = app_name(&path);
        let preference = field(&pref(&path).unwrap_or_default(), "GpuPreference")
            .unwrap_or(0)
            .clamp(0, 2);
        let value = path.clone();
        let mut row = popup(
            "",
            &[
                "Deixar o Windows decidir",
                "Economia de energia",
                "Alto desempenho",
            ],
            move || preference,
            move |i| {
                changed(set_field(&value, "GpuPreference", i));
            },
        );
        row.label = format!("{}{name}", crate::RAW_TITLE);
        row.icon = 0xECAA;
        row.icon_color = C_GRAY;
        let image_path = path.trim().trim_matches('"');
        let expanded = unsafe {
            use comum::windows::Win32::System::Environment::ExpandEnvironmentStringsW;
            let source = HSTRING::from(image_path);
            let needed = ExpandEnvironmentStringsW(&source, None);
            let mut buffer = vec![0u16; needed as usize];
            if needed > 0 && ExpandEnvironmentStringsW(&source, Some(&mut buffer)) == needed {
                from_w(&buffer)
            } else {
                image_path.to_owned()
            }
        };
        if let Ok(file) = shell_icon_path(&expanded) {
            row.icon_draw = Some(application_icon(file));
        }
        rows.push(row);
    }
    p.groups
        .push(g(rows, "Preferência de GPU por aplicativo", ""));
    p.groups.push(g0(vec![uri(
        "Mais ajustes gráficos…",
        "ms-settings:display-advancedgraphics",
        0,
        0,
    )]));
    p
}

fn application_icon(path: String) -> FDraw {
    let bitmap: RefCell<Option<(ID2D1RenderTarget, Option<ID2D1Bitmap>)>> = RefCell::new(None);
    Rc::new(move |c, rect| {
        let mut bitmap = bitmap.borrow_mut();
        if bitmap.as_ref().is_none_or(|(target, _)| target != &c.rt) {
            *bitmap = Some((c.rt.clone(), app2d::executable_icon_on(&c.rt, &path)));
        }
        if let Some((_, Some(icon))) = bitmap.as_ref() {
            unsafe {
                c.rt.DrawBitmap(
                    icon,
                    Some(&rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        } else {
            crate::tile(c, rect, 0xECAA, C_GRAY, "");
        }
    })
}

fn shell_icon_path(path: &str) -> std::io::Result<String> {
    let file = std::fs::canonicalize(path)?;
    let path = file.to_string_lossy();
    Ok(match path.strip_prefix(r"\\?\UNC\") {
        Some(network) => format!(r"\\{network}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned(),
    })
}

pub(super) fn night_shift() -> Page {
    let mut p = Page::default();
    let night = Nightlight::new();
    let state_readable = match night.read_state() {
        Ok(state) => {
            let active = state.is_active();
            p.groups.push(g0(vec![toggle(
                "Night Shift",
                move || active,
                |v| changed(Nightlight::new().set_active(v).is_ok()),
                "",
            )]));
            true
        }
        Err(_) => {
            let mut message = note(&tr("O estado da luz noturna ainda não está disponível. Ative a luz noturna nos Ajustes do Windows e atualize esta página."));
            message.height = 65.0;
            p.groups.push(g0(vec![message]));
            false
        }
    };
    if let Ok(settings) = night.read_settings() {
        let kelvin = Rc::new(Cell::new(
            settings
                .color_temperature()
                .unwrap_or(4500)
                .clamp(1200, 6500),
        ));
        let get = kelvin.clone();
        let draft = kelvin.clone();
        let scheduled = match settings.mode() {
            ScheduleMode::Off => 0,
            ScheduleMode::SunsetToSunrise => 1,
            ScheduleMode::SetHours => 2,
        };
        let mut rows = vec![
            slider(
                "Temperatura da cor",
                0.0,
                5300.0,
                move || f32::from(6500 - get.get()),
                move |v| {
                    draft.set((6500.0 - (v / 50.0).round() * 50.0).round() as i16);
                },
                &g1(0xE706),
                &g1(0xE706),
            ),
            link_v(
                "Aplicar temperatura da cor",
                {
                    let kelvin = kelvin.clone();
                    move || {
                        let ok = ColorTemperature::new(kelvin.get() as u16)
                            .and_then(|t| {
                                let night = Nightlight::new();
                                if state_readable {
                                    night.apply_color_temperature(t)
                                } else {
                                    night.set_color_temperature(t)
                                }
                            })
                            .is_ok();
                        changed(ok);
                    }
                },
                0,
                0,
                move || format!("{} K", kelvin.get()),
            ),
            note(&format!("{}  ↔  {}", tr("Menos quente"), tr("Mais quente"))),
            popup(
                "Programação",
                &[
                    "Desativado",
                    "Do pôr do sol ao nascer do sol",
                    "Personalizado",
                ],
                move || scheduled,
                |i| {
                    let schedule = match i {
                        1 => Schedule::SunsetToSunrise,
                        2 => Schedule::SetHours {
                            start: None,
                            end: None,
                        },
                        _ => Schedule::Off,
                    };
                    changed(
                        Nightlight::new()
                            .update_settings(|s| s.set_schedule(schedule))
                            .is_ok(),
                    );
                },
            ),
        ];
        if scheduled == 2 {
            rows.push(time_row("Hora de início", settings.schedule_start(), true));
            rows.push(time_row("Hora de término", settings.schedule_end(), false));
        }
        p.groups.push(g0(rows));
    } else {
        p.groups.push(g0(vec![note(&tr(
            "O Windows não disponibilizou os ajustes de luz noturna.",
        ))]));
    }
    p.groups.push(g0(vec![
        link("Atualizar", rebuild, 0, 0),
        uri(
            "Abrir Luz noturna do Windows…",
            "ms-settings:nightlight",
            0,
            0,
        ),
    ]));
    p
}

fn time_row(label: &'static str, time: TimeOfDay, is_start: bool) -> Row {
    link_v(
        label,
        move || {
            ask_text(
                label,
                "Informe a hora no formato HH:MM.",
                "Aplicar",
                false,
                Rc::new(move |input| {
                    let Ok(time) = input.trim().parse::<TimeOfDay>() else {
                        changed(false);
                        return;
                    };
                    changed(
                        Nightlight::new()
                            .update_settings(|settings| {
                                settings.set_schedule(Schedule::SetHours {
                                    start: is_start.then_some(time),
                                    end: (!is_start).then_some(time),
                                })
                            })
                            .is_ok(),
                    );
                }),
                &time.to_string(),
            )
        },
        0,
        0,
        move || time.to_string(),
    )
}
