use crate::display_windows as win;
use crate::modelo::*;
use crate::paginas::*;
use crate::{ask_text, rebuild, text, window};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use win::Display;

thread_local! {
    static SELECTED: RefCell<String> = const { RefCell::new(String::new()) };
    static SHOW_ALL: Cell<bool> = const { Cell::new(false) };
}

const MORE: &str = "Mais ajustes de tela…";
const RECOMMENDED: &str = "Recomendado";
const UNSUPPORTED: &str = "Não compatível";
const UNKNOWN: &str = "Indisponível";

pub(super) fn changed(ok: bool) {
    if !ok {
        unsafe {
            MessageBoxW(
                window(),
                &HSTRING::from(tr("O Windows não aplicou o ajuste.")),
                &HSTRING::from(tr("Telas")),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    rebuild();
}

fn picked(displays: &[Display]) -> Option<usize> {
    SELECTED
        .with(|selected| displays.iter().position(|d| d.id == *selected.borrow()))
        .or_else(|| {
            displays.iter().position(|d| {
                let p = win::position(&d.mode);
                p.x == 0 && p.y == 0
            })
        })
        .or_else(|| (!displays.is_empty()).then_some(0))
}

fn select(display: &Display) {
    SELECTED.with(|selected| selected.replace(display.id.clone()));
    rebuild();
}

fn name(d: &Display) -> String {
    if d.name.is_empty() {
        tr("Tela").to_string()
    } else {
        d.name.clone()
    }
}

fn selector(displays: &[Display], selected: usize) -> Row {
    let labels = displays
        .iter()
        .enumerate()
        .map(|(i, d)| format!("{}{} · {}", crate::RAW_TITLE, i + 1, name(d)))
        .collect();
    let displays = displays.to_vec();
    popup_v(
        "Tela",
        labels,
        move || selected as i32,
        move |i| select(&displays[i as usize]),
    )
}

fn arrangement_rects(displays: &[Display], area: RectF) -> Vec<RectF> {
    let bounds: Vec<_> = displays
        .iter()
        .map(|d| {
            if !d.active {
                return None;
            }
            let p = win::position(&d.mode);
            Some(rf(
                p.x as f32,
                p.y as f32,
                p.x as f32 + d.mode.dmPelsWidth as f32,
                p.y as f32 + d.mode.dmPelsHeight as f32,
            ))
        })
        .collect();
    let left = bounds
        .iter()
        .flatten()
        .map(|r| r.left)
        .fold(f32::INFINITY, f32::min);
    let top = bounds
        .iter()
        .flatten()
        .map(|r| r.top)
        .fold(f32::INFINITY, f32::min);
    let width = bounds
        .iter()
        .flatten()
        .map(|r| r.right)
        .fold(f32::NEG_INFINITY, f32::max)
        - left;
    let height = bounds
        .iter()
        .flatten()
        .map(|r| r.bottom)
        .fold(f32::NEG_INFINITY, f32::max)
        - top;
    let scale =
        ((area.right - area.left - 20.0).max(1.0) / width.max(1.0)).min(132.0 / height.max(1.0));
    let x = (area.left + area.right - width * scale) / 2.0;
    let y = area.top + (150.0 - height * scale) / 2.0;
    let inactive = displays.iter().filter(|d| !d.active).count();
    let tile_width = ((area.right - area.left - 20.0) / inactive.max(1) as f32).clamp(4.0, 60.0);
    let mut tile_x = (area.left + area.right - tile_width * inactive as f32) / 2.0;
    bounds
        .into_iter()
        .map(|r| {
            if let Some(r) = r {
                rf(
                    x + (r.left - left) * scale,
                    y + (r.top - top) * scale,
                    x + (r.right - left) * scale,
                    y + (r.bottom - top) * scale,
                )
            } else {
                let left = tile_x;
                tile_x += tile_width;
                rf(left, area.top + 149.0, tile_x, area.top + 181.0)
            }
        })
        .collect()
}

fn arrangement(displays: &[Display], selected: usize) -> Row {
    let draw = displays.to_vec();
    let click = displays.to_vec();
    let height = if displays.iter().any(|d| !d.active) {
        220.0
    } else {
        182.0
    };
    on_click_at(
        custom(height, move |c, area| unsafe {
            let rects = arrangement_rects(&draw, area);
            for (i, r) in rects.iter().enumerate() {
                if rects[..i].iter().any(|other| other == r) {
                    continue;
                }
                let indices: Vec<_> = rects
                    .iter()
                    .enumerate()
                    .filter(|(_, other)| *other == r)
                    .map(|(index, _)| index)
                    .collect();
                let active = indices.contains(&selected);
                let r = inflate(*r, -1.0);
                fill_rr(
                    c,
                    r,
                    5.0,
                    if active {
                        c.accent
                    } else if draw[i].active {
                        col(0.20, 0.30, 0.45, 1.0)
                    } else {
                        col(0.36, 0.36, 0.38, 1.0)
                    },
                );
                stroke_rr(c, r, 5.0, c.line, 1.0);
                let numbers = indices
                    .iter()
                    .map(|i| (i + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(" / ");
                text(c, &numbers, r, &c.center, col(1.0, 1.0, 1.0, 1.0));
            }
            crate::text_raw(
                c,
                &name(&draw[selected]),
                rf(area.left, area.bottom - 31.0, area.right, area.bottom),
                &c.center,
                c.text,
            );
        }),
        move |p, area| {
            let rects = arrangement_rects(&click, area);
            let hit = (1..=click.len())
                .map(|offset| (selected + offset) % click.len())
                .find(|&i| {
                    let r = rects[i];
                    p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom
                });
            if let Some(i) = hit {
                select(&click[i]);
            }
        },
    )
}

thread_local! {
    static IDENTIFY_OVERLAYS: RefCell<Vec<(HWND, HFONT)>> = const { RefCell::new(Vec::new()) };
}

fn identify(displays: &[Display]) {
    close_identify_overlays();
    let mut overlays = Vec::new();
    let mut seen = Vec::new();
    for (i, d) in displays.iter().enumerate() {
        if !d.active || seen.contains(&d.source) {
            continue;
        }
        seen.push(d.source.clone());
        let caption = HSTRING::from(
            displays
                .iter()
                .enumerate()
                .skip(i)
                .filter(|(_, other)| other.active && other.source == d.source)
                .map(|(n, _)| (n + 1).to_string())
                .collect::<Vec<_>>()
                .join(" / "),
        );
        let p = win::position(&d.mode);
        unsafe {
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                &caption,
                WS_POPUP | WS_BORDER | WINDOW_STYLE(0x0201),
                p.x + 32,
                p.y + 32,
                180,
                90,
                None,
                None,
                None,
                None,
            ) else {
                continue;
            };
            let font = GetStockObject(ANSI_VAR_FONT);
            let large = CreateFontW(50, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 0, 0, w!("Segoe UI"));
            SendMessageW(
                hwnd,
                WM_SETFONT,
                WPARAM(if large.is_invalid() {
                    font.0 as usize
                } else {
                    large.0 as usize
                }),
                LPARAM(1),
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            overlays.push((hwnd, large));
        }
    }
    IDENTIFY_OVERLAYS.with(|active| {
        let mut active = active.borrow_mut();
        for (hwnd, font) in overlays {
            unsafe {
                if SetTimer(hwnd, 1, 1800, Some(close_identify)) != 0 {
                    active.push((hwnd, font));
                } else {
                    destroy_identify(hwnd, font);
                }
            }
        }
    });
}

unsafe fn destroy_identify(hwnd: HWND, font: HFONT) {
    let _ = KillTimer(hwnd, 1);
    let _ = DestroyWindow(hwnd);
    if !font.is_invalid() {
        let _ = DeleteObject(font);
    }
}

unsafe extern "system" fn close_identify(hwnd: HWND, _: u32, _: usize, _: u32) {
    IDENTIFY_OVERLAYS.with(|active| {
        let mut active = active.borrow_mut();
        if let Some(index) = active.iter().position(|(overlay, _)| *overlay == hwnd) {
            let (hwnd, font) = active.swap_remove(index);
            destroy_identify(hwnd, font);
        }
    });
}

pub fn close_identify_overlays() {
    IDENTIFY_OVERLAYS.with(|active| {
        for (hwnd, font) in active.take() {
            unsafe { destroy_identify(hwnd, font) }
        }
    });
}

fn reposition(displays: Vec<Display>, index: usize) {
    let d = &displays[index];
    let p = win::position(&d.mode);
    ask_text(
        "Posição da tela",
        "Informe X e Y em pixels, separados por espaço.",
        "Aplicar",
        false,
        Rc::new(move |input| {
            let values = input
                .split_whitespace()
                .map(str::parse::<i32>)
                .collect::<std::result::Result<Vec<_>, _>>();
            let Ok(values) = values else {
                changed(false);
                return;
            };
            let [x, y] = values.as_slice() else {
                changed(false);
                return;
            };
            if !(-32768..=32767).contains(x) || !(-32768..=32767).contains(y) {
                changed(false);
                return;
            }
            changed(win::position_displays(
                &displays,
                &displays[index],
                POINT { x: *x, y: *y },
                false,
            ));
        }),
        &format!("{} {}", p.x, p.y),
    );
}

fn resolution(d: &Display, modes: &[DEVMODEW]) -> Group {
    let show_all = SHOW_ALL.with(Cell::get);
    let current = (d.mode.dmPelsWidth, d.mode.dmPelsHeight);
    let native = d.native;
    let mut sizes: Vec<_> = modes
        .iter()
        .map(|m| (m.dmPelsWidth, m.dmPelsHeight))
        .chain([current])
        .collect();
    sizes.retain(|&(w, h)| {
        h != 0
            && (show_all
                || (w, h) == native
                || (w as f64 / h as f64 - current.0 as f64 / current.1 as f64).abs() < 0.02)
    });
    sizes.sort_unstable_by_key(|&(w, h)| (std::cmp::Reverse(u64::from(w) * u64::from(h)), w, h));
    sizes.dedup();
    let d = d.clone();
    let draw = sizes.clone();
    let list = on_click_at(
        custom(draw.len() as f32 * 33.0 + 8.0, move |c, area| {
            for (i, &(w, h)) in draw.iter().enumerate() {
                let top = area.top + 4.0 + 33.0 * i as f32;
                let r = rf(area.left + 7.0, top, area.right - 7.0, top + 32.0);
                unsafe {
                    if (w, h) == current {
                        fill_rr(
                            c,
                            r,
                            6.0,
                            if c.dark {
                                col(1.0, 1.0, 1.0, 0.16)
                            } else {
                                col(0.0, 0.0, 0.0, 0.08)
                            },
                        );
                    }
                    let label = if (w, h) == native {
                        format!("{w} × {h}  ({})", tr(RECOMMENDED))
                    } else {
                        format!("{w} × {h}")
                    };
                    text(
                        c,
                        &label,
                        rf(r.left + 10.0, r.top, r.right - 9.0, r.bottom),
                        &c.body,
                        c.text,
                    );
                }
            }
        }),
        move |p, area| {
            let offset = p.y - area.top - 4.0;
            if offset < 0.0 || p.x < area.left + 7.0 || p.x >= area.right - 7.0 {
                return;
            }
            let index = (offset / 33.0) as usize;
            if let Some(&(w, h)) = sizes.get(index).filter(|size| **size != current) {
                let mut mode = d.mode;
                mode.dmPelsWidth = w;
                mode.dmPelsHeight = h;
                mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
                changed(win::apply_mode(&d, &mode));
            }
        },
    );
    g(
        vec![
            list,
            toggle(
                "Mostrar todas as resoluções",
                || SHOW_ALL.with(Cell::get),
                |on| {
                    SHOW_ALL.with(|value| value.set(on));
                    rebuild();
                },
                "",
            ),
        ],
        "Resolução",
        "",
    )
}

fn refresh(d: &Display, modes: &[DEVMODEW]) -> Row {
    let mut current = d.path.targetInfo.refreshRate;
    if current.Denominator == 0 {
        current.Numerator = d.mode.dmDisplayFrequency;
        current.Denominator = 1;
    }
    let rates = win::refresh_rates(d, modes);
    let selected = rates
        .iter()
        .position(|&(n, den)| win::same_rate((n, den), (current.Numerator, current.Denominator)))
        .map_or(-1, |i| i as i32);
    if rates.is_empty() {
        return value_s("Taxa de atualização", &tr(UNKNOWN));
    }
    let labels = rates.iter().map(|&(n, den)| hz(n, den)).collect();
    let d = d.clone();
    popup_v(
        "Taxa de atualização",
        labels,
        move || selected,
        move |i| {
            if i != selected {
                changed(win::set_refresh(&d, rates[i as usize]));
            }
        },
    )
}

fn hz(n: u32, d: u32) -> String {
    if d == 0 || n <= 1 {
        return tr(UNKNOWN).to_string();
    }
    let rate = format!("{:.2}", n as f64 / d as f64);
    format!("{} Hz", rate.trim_end_matches('0').trim_end_matches('.'))
}

pub fn page() -> Page {
    let displays = win::displays();
    let mut p = Page::default();
    let Some(index) = picked(&displays) else {
        p.groups.push(g0(vec![
            note(&tr(UNKNOWN)),
            uri(MORE, "ms-settings:display", 0, 0),
        ]));
        return p;
    };
    let d = displays[index].clone();
    p.groups.push(plain(arrangement(&displays, index)));
    let identify_displays = displays.clone();
    let main_displays = displays.clone();
    let position_displays = displays.clone();
    let topology_display = d.clone();
    let pos = win::position(&d.mode);
    let primary = d.active && pos.x == 0 && pos.y == 0;
    let duplicate = displays.iter().enumerate().any(|(i, a)| {
        a.active
            && displays[..i]
                .iter()
                .any(|b| b.active && a.source == b.source)
    });
    let mut arrangement_rows = vec![
        selector(&displays, index),
        link(
            "Identificar telas",
            move || identify(&identify_displays),
            0,
            0,
        ),
    ];
    let topology_index = if duplicate {
        1
    } else if displays.iter().filter(|d| d.active).count() > 1 {
        0
    } else {
        2
    };
    arrangement_rows.push(popup(
        "Modo de várias telas",
        &[
            "Estender telas",
            "Duplicar telas",
            "Mostrar só na tela selecionada",
        ],
        move || topology_index,
        move |i| {
            if i != topology_index || i == 2 {
                changed(win::topology(&topology_display, i));
            }
        },
    ));
    if primary {
        arrangement_rows.push(value_s("Tela principal", &tr("Sim")));
    } else if d.active {
        arrangement_rows.push(link(
            "Definir como tela principal",
            move || {
                changed(win::position_displays(
                    &main_displays,
                    &main_displays[index],
                    POINT::default(),
                    true,
                ))
            },
            0,
            0,
        ));
        arrangement_rows.push(link_v(
            "Posição da tela",
            move || reposition(position_displays.clone(), index),
            0,
            0,
            move || format!("{}, {}", pos.x, pos.y),
        ));
    }
    p.groups.push(g0(arrangement_rows));
    if !d.active {
        p.groups.push(g0(vec![
            value_s("Tela", &tr("Desativado")),
            uri(MORE, "ms-settings:display", 0, 0),
        ]));
        return p;
    }
    let modes = win::modes(&d.source);
    p.groups.push(resolution(&d, &modes));
    let orientation = win::orientation(&d.mode) as i32;
    let rotation = d.clone();
    p.groups.push(g0(vec![
        brightness(&d),
        refresh(&d, &modes),
        popup(
            "Orientação da tela",
            &[
                "Paisagem",
                "Retrato",
                "Paisagem (invertida)",
                "Retrato (invertido)",
            ],
            move || orientation,
            move |i| {
                if i != orientation {
                    changed(win::apply_mode(
                        &rotation,
                        &win::rotate(rotation.mode, i as u32),
                    ));
                }
            },
        ),
    ]));
    let scale_value = win::scale(&d)
        .map(|(i, _, _)| format!("{}%", win::SCALES[i]))
        .unwrap_or_default();
    p.groups.push(g0(vec![
        link_v(
            "Escala",
            || push_page("Escala", scale),
            0,
            0,
            move || scale_value.clone(),
        ),
        link("Cor e HDR", || push_page("Cor e HDR", color), 0, 0),
        link(
            "Gráficos",
            || push_page("Gráficos", super::display_extras::graphics),
            0,
            0,
        ),
        link("Avançado…", || push_page("Tela avançada", advanced), 0, 0),
        link(
            "Night Shift…",
            || push_page("Night Shift", super::display_extras::night_shift),
            0,
            0,
        ),
    ]));
    p.groups
        .push(g0(vec![uri(MORE, "ms-settings:display", 0, 0)]));
    p
}

fn brightness(d: &Display) -> Row {
    let id = (d.id.clone(), d.source.clone());
    if let Some(value) = win::brightness(&id) {
        let get = id.clone();
        slider(
            "Brilho",
            0.0,
            1.0,
            move || win::cached_brightness(&get).unwrap_or(value),
            move |v| win::set_brightness(&id, v),
            &g1(0xE706),
            &g1(0xE706),
        )
    } else {
        value_s("Brilho", &tr(UNKNOWN))
    }
}

fn detail() -> (Page, Option<Display>) {
    let displays = win::displays();
    let mut p = Page::default();
    let display = picked(&displays).map(|i| {
        p.groups.push(g0(vec![selector(&displays, i)]));
        displays[i].clone()
    });
    let display = display.filter(|d| d.active);
    if display.is_none() {
        p.groups.push(g0(vec![note(&tr(UNKNOWN))]));
    }
    (p, display)
}

fn scale() -> Page {
    let (mut p, d) = detail();
    let Some(d) = d else { return p };
    let custom_dpi = super::display_extras::custom_dpi();
    if let Some((current, recommended, max)) = win::scale(&d).filter(|_| custom_dpi.is_none()) {
        let options = win::SCALES[..=max]
            .iter()
            .enumerate()
            .map(|(i, value)| {
                if i == recommended {
                    format!("{value}% ({})", tr(RECOMMENDED))
                } else {
                    format!("{value}%")
                }
            })
            .collect();
        p.groups.push(g0(vec![popup_v(
            "Escala",
            options,
            move || current as i32,
            move |i| {
                if i != current as i32 {
                    changed(win::set_scale(&d, i));
                }
            },
        )]));
    } else {
        p.groups.push(g0(vec![value_s("Escala", &tr(UNKNOWN))]));
    }
    let value = custom_dpi.map(|dpi| (dpi * 100 + 48) / 96).unwrap_or(100);
    let warning = "A escala personalizada afeta todas as telas. Alguns textos e aplicativos podem ficar ilegíveis. Saia da sessão para aplicar.";
    let mut rows = vec![
        note(&tr(warning)),
        link_v(
            "Escala personalizada",
            move || {
                ask_text(
                    "Escala personalizada",
                    "Informe um valor de 100 a 500%.",
                    "Aplicar",
                    false,
                    Rc::new(|input| {
                        let percent = input
                            .trim()
                            .trim_end_matches('%')
                            .trim()
                            .parse::<u32>()
                            .ok();
                        changed(
                            percent
                                .filter(|v| (100..=500).contains(v))
                                .is_some_and(|v| super::display_extras::set_custom_dpi(Some(v))),
                        );
                    }),
                    &value.to_string(),
                );
            },
            0,
            0,
            move || custom_dpi.map(|_| format!("{value}%")).unwrap_or_default(),
        ),
    ];
    rows[0].height = 68.0;
    if custom_dpi.is_some() {
        rows.push(link(
            "Desativar escala personalizada",
            || changed(super::display_extras::set_custom_dpi(None)),
            0,
            0,
        ));
    }
    p.groups.push(g0(rows));
    p.groups.push(g0(vec![uri(
        "Tamanho do texto",
        "ms-settings:easeofaccess-display",
        0,
        0,
    )]));
    p
}

fn advanced() -> Page {
    let (mut p, d) = detail();
    let Some(d) = d else { return p };
    let mut rows = vec![value_s(
        "Tela",
        &format!("{}{} · {}", crate::RAW_TITLE, name(&d), d.gpu),
    )];
    let actual = d.path.targetInfo.refreshRate;
    rows.push(value_s(
        "Modo da área de trabalho",
        &format!(
            "{} × {} · {}",
            d.mode.dmPelsWidth,
            d.mode.dmPelsHeight,
            hz(actual.Numerator, actual.Denominator)
        ),
    ));
    let signal = d
        .signal
        .map(|s| {
            format!(
                "{} × {} · {}",
                s.activeSize.cx,
                s.activeSize.cy,
                hz(s.vSyncFreq.Numerator, s.vSyncFreq.Denominator)
            )
        })
        .unwrap_or_else(|| tr(UNKNOWN).to_string());
    rows.push(value_s("Modo de sinal ativo", &signal));
    let drr = win::dynamic_refresh(&d);
    rows.push(value_s(
        "Taxa de atualização variável",
        &tr(if drr.is_some() {
            "Compatível"
        } else {
            UNKNOWN
        }),
    ));
    if let Some(info) = win::color(&d) {
        rows.push(value_s("Profundidade de cor", &info.bits.to_string()));
        rows.push(value_s(
            "Formato de cor",
            match info.encoding {
                0 => "RGB",
                1 => "YCbCr 4:4:4",
                2 => "YCbCr 4:2:2",
                3 => "YCbCr 4:2:0",
                _ => "—",
            },
        ));
        rows.push(value_s(
            "Espaço de cor",
            match info.mode {
                2 => "HDR",
                1 => "WCG",
                _ => "SDR",
            },
        ));
    }
    rows.push(uri("Propriedades do adaptador de vídeo", "desk.cpl", 0, 0));
    p.groups.push(g0(rows));
    let refresh = refresh(&d, &win::modes(&d.source));
    let dynamic = if let Some(active) = drr {
        toggle(
            "Taxa de atualização dinâmica",
            move || active,
            move |v| changed(win::set_dynamic_refresh(&d, v)),
            "",
        )
    } else {
        value_s("Taxa de atualização dinâmica", &tr(UNSUPPORTED))
    };
    p.groups.push(g0(vec![refresh, dynamic]));
    p
}

fn color() -> Page {
    let (mut p, d) = detail();
    let Some(d) = d else { return p };
    let hdr = win::color(&d);
    let mut rows = vec![if let Some(info) = hdr.filter(|info| info.hdr_supported) {
        let d = d.clone();
        toggle(
            "HDR",
            move || info.hdr_enabled,
            move |enabled| changed(win::set_hdr(&d, enabled, info.modern)),
            "",
        )
    } else {
        value_s("HDR", &tr(UNSUPPORTED))
    }];
    let streaming = super::display_extras::hdr_video_streaming();
    rows.push(value_s(
        "Streaming de vídeo HDR",
        &tr(match streaming {
            Some(true) => "Ativado",
            Some(false) => "Desativado",
            None => UNKNOWN,
        }),
    ));
    let acm = "Gerenciar cores dos aplicativos automaticamente";
    if let Some(info) = hdr.filter(|info| info.wcg_supported && !info.hdr_enabled) {
        let d = d.clone();
        rows.push(toggle(
            acm,
            move || info.wcg_enabled,
            move |v| changed(win::set_wcg(&d, v)),
            "",
        ));
    } else {
        rows.push(value_s(acm, &tr(UNSUPPORTED)));
    }
    p.groups.push(g0(rows));
    let profiles = win::color_profiles(&d);
    let mut rows = if profiles.is_empty() {
        vec![note(&tr("Nenhum perfil de cor associado."))]
    } else {
        profiles
            .iter()
            .map(|file| value_s("", &format!("{}{file}", crate::RAW_TITLE)))
            .collect()
    };
    rows.push(uri("Calibrar cores da tela…", "dccw.exe", 0, 0));
    p.groups.push(g(rows, "Perfis de cor ICC", ""));
    p
}
