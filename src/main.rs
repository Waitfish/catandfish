#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod appearance;
mod csv_export;
mod dashboard;
mod device_table;
mod discovery;
mod ip_config;
mod ip_config_page;
mod lan;
mod layer2;
mod layer2_page;
mod layer2_table;
mod mdns;
mod nbns;
mod npcap;
mod onvif;
mod oui;
mod preferences;
mod settings_page;
mod ssdp;
mod tcp;
mod title_bar;

use std::{borrow::Cow, io, rc::Rc, time::Duration};

use dashboard::Dashboard;
use gpui::{
    App, Application, AssetSource, Bounds, Context, Entity, Focusable, FontWeight, KeyBinding,
    SharedString, TextRun, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div,
    prelude::*, px, size,
};
use gpui_base::{
    Tab, Tabs,
    motion::{Transition, transition},
};
use gpui_component::{ActiveTheme, Icon, Root, TitleBar, input::InputState};
use gpui_kit_assets::IconName;
use gpui_platform_windows::WindowsPlatform;
use layer2_page::Layer2Page;
use preferences::{Appearance, Locale, Preferences, RESTART_ARGUMENT, SETTINGS_ARGUMENT};
use settings_page::SettingsPage;

actions!(catandfish, [FocusDeviceSearch]);

const APP_NAME: &str = env!("CARGO_PKG_DESCRIPTION");
const APP_LOGO: &str = "branding/logo.png";

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == APP_LOGO {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/logo.png"))));
        }
        gpui_kit_assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        if path == "branding" {
            return Ok(vec![APP_LOGO.into()]);
        }
        gpui_kit_assets::AllAssets.list(path)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (prefs, read_error) = Preferences::load();
    let relaunched = std::env::args_os().any(|arg| arg == RESTART_ARGUMENT);
    let open_settings = std::env::args_os().any(|arg| arg == SETTINGS_ARGUMENT);
    let elevation_error = if prefs.launch_elevated && !relaunched && !preferences::is_elevated() {
        match preferences::relaunch_elevated(open_settings) {
            Ok(()) => return Ok(()),
            Err(error) => Some(error),
        }
    } else {
        None
    };

    let platform = WindowsPlatform::new(false)?;
    Application::with_platform(Rc::new(platform))
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_component::init(cx);
            cx.bind_keys([KeyBinding::new("ctrl-f", FocusDeviceSearch, None)]);
            cx.set_global(prefs);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    ..TitleBar::title_bar_options()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1460.), px(760.)),
                    cx,
                ))),
                window_min_size: Some(size(px(760.), px(430.))),
                ..TitleBar::window_options()
            };
            let opening = cx.open_window(options, move |window, cx| {
                let shell =
                    cx.new(|cx| Shell::new(window, cx, read_error, elevation_error, open_settings));
                let search_owner = shell.downgrade();
                let handle = window.window_handle();
                cx.on_action(move |_: &FocusDeviceSearch, cx| {
                    let Some(shell) = search_owner.upgrade() else {
                        return;
                    };
                    let Some(input) = shell.read(cx).device_search(cx) else {
                        return;
                    };
                    let focus = input.read(cx).focus_handle(cx);
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| focus.focus(window, cx));
                    });
                });
                cx.new(|cx| Root::new(shell, window, cx))
            });
            cx.spawn(async move |cx| {
                let result = opening.await;
                let _ = cx.update(|cx| match result {
                    Ok(_) => cx.activate(true),
                    Err(error) => {
                        eprintln!("{error}");
                        cx.quit();
                    }
                });
            })
            .detach();
        });
    Ok(())
}

#[derive(Clone, Copy)]
enum Page {
    Discovery,
    Layer2,
    Settings,
}

const PAGES: [Page; 3] = [Page::Discovery, Page::Layer2, Page::Settings];

impl Page {
    fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::Discovery => locale.text("局域网设备发现", "LAN discovery"),
            Self::Layer2 => locale.text("二层设备监听", "Layer 2 listener"),
            Self::Settings => locale.text("设置", "Settings"),
        }
    }
}

struct Shell {
    active: usize,
    discovery: Entity<Dashboard>,
    layer2: Option<Entity<Layer2Page>>,
    settings: Option<Entity<SettingsPage>>,
    read_error: Option<String>,
    elevation_error: Option<io::Error>,
    elevated: bool,
}

impl Shell {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        read_error: Option<String>,
        elevation_error: Option<io::Error>,
        open_settings: bool,
    ) -> Self {
        cx.global::<Preferences>().clone().apply(window, cx);
        let open_settings = open_settings || elevation_error.is_some() || read_error.is_some();
        let mut shell = Self {
            active: 0,
            discovery: cx.new(|cx| Dashboard::new(window, cx)),
            layer2: None,
            settings: None,
            read_error,
            elevation_error,
            elevated: preferences::is_elevated(),
        };
        let discovery_filter = shell.discovery.read(cx).filter_input().clone();
        cx.observe(&discovery_filter, |_, _, cx| cx.notify())
            .detach();
        if open_settings {
            shell.select(Page::Settings as usize, window, cx);
        }
        cx.observe_global::<Preferences>(|_, cx| cx.notify())
            .detach();
        cx.observe_window_appearance(window, |_, window, cx| {
            let prefs = cx.global::<Preferences>().clone();
            if prefs.appearance == Appearance::System {
                prefs.apply(window, cx);
                cx.notify();
            }
        })
        .detach();
        shell
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = PAGES.get(index) else { return };
        if matches!(page, Page::Layer2) {
            if let Some(listener) = &self.layer2 {
                listener.update(cx, |listener, cx| listener.refresh(window, cx));
            } else {
                let page = cx.new(|cx| Layer2Page::new(window, cx));
                let filter = page.read(cx).filter_input().clone();
                cx.observe(&filter, |_, _, cx| cx.notify()).detach();
                self.layer2 = Some(page);
            }
        }
        if matches!(page, Page::Settings) && self.settings.is_none() {
            let read_error = self.read_error.take();
            let elevation_error = self.elevation_error.take();
            self.settings =
                Some(cx.new(|cx| SettingsPage::new(window, cx, read_error, elevation_error)));
        }
        self.active = index;
        cx.notify();
    }

    fn device_search<'a>(&'a self, cx: &'a App) -> Option<&'a Entity<InputState>> {
        match PAGES[self.active] {
            Page::Discovery => Some(self.discovery.read(cx).filter_input()),
            Page::Layer2 => Some(self.layer2.as_ref()?.read(cx).filter_input()),
            Page::Settings => None,
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = Locale::get(cx);
        let palette = appearance::Palette::new(cx.theme().is_dark());
        let names = PAGES.map(|page| SharedString::from(page.label(locale)));
        let widths = names.each_ref().map(|name| {
            let mut font = gpui::font(cx.theme().font_family.clone());
            font.weight = FontWeight::SEMIBOLD;
            let label = window.text_system().layout_line(
                name.clone(),
                cx.theme().font_size,
                &[TextRun {
                    len: name.len(),
                    font,
                    color: palette.text,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            label.width.ceil() + px(24.)
        });
        let marker = widths[..self.active]
            .iter()
            .fold(px(0.), |left, width| left + *width + px(2.))
            + (widths[self.active] - px(16.)) / 2.;
        let marker = transition(
            "tool-tab-indicator",
            marker,
            Transition::new(Duration::from_millis(250)),
            window,
            cx,
        );
        let body = match PAGES[self.active] {
            Page::Discovery => self.discovery.clone().into_any_element(),
            Page::Layer2 => self.layer2.as_ref().unwrap().clone().into_any_element(),
            Page::Settings => self.settings.as_ref().unwrap().clone().into_any_element(),
        };
        let search = self.device_search(cx).map(|input| {
            let label = match PAGES[self.active] {
                Page::Discovery => locale.text("搜索局域网设备", "Search LAN devices"),
                Page::Layer2 => locale.text("搜索二层设备", "Search Layer 2 devices"),
                Page::Settings => unreachable!(),
            };
            (input, label)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(cx.theme().font_family.clone())
            .text_size(cx.theme().font_size)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(title_bar::render(search, palette, locale, window, cx))
            .child(
                div()
                    .h(px(48.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        Tabs::new("tools")
                            .relative()
                            .flex()
                            .gap(px(2.))
                            .children(names.into_iter().enumerate().map(|(index, name)| {
                                let active = self.active == index;
                                Tab::new(("tool-tab", index))
                                    .selected(active)
                                    .set_position(index + 1, PAGES.len())
                                    .accessibility_label(name.clone())
                                    .w(widths[index])
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .whitespace_nowrap()
                                    .text_color(if active { palette.text } else { palette.muted })
                                    .when(active, |tab| tab.font_weight(FontWeight::SEMIBOLD))
                                    .hover(|style| style.bg(palette.hover).text_color(palette.text))
                                    .child(name)
                                    .on_click(cx.listener(move |shell, _, window, cx| {
                                        shell.select(index, window, cx)
                                    }))
                            }))
                            .child(
                                div()
                                    .absolute()
                                    .left(marker)
                                    .bottom(px(2.))
                                    .w(px(16.))
                                    .h(px(3.))
                                    .rounded_full()
                                    .bg(palette.accent),
                            ),
                    ),
            )
            .child(div().flex_1().min_h_0().w_full().child(body))
            .child(
                div()
                    .h(px(30.))
                    .px(px(16.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(cx.theme().font_size * 0.85)
                    .text_color(palette.muted)
                    .child(
                        div()
                            .px(px(8.))
                            .border_1()
                            .border_color(palette.border)
                            .rounded_full()
                            .child(concat!("v", env!("CARGO_PKG_VERSION"))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(8.))
                            .border_1()
                            .border_color(palette.border)
                            .rounded_full()
                            .child(Icon::new(IconName::Shield).size(px(12.)))
                            .child(if self.elevated {
                                locale.text("管理员权限", "Administrator")
                            } else {
                                locale.text("标准权限", "Standard privileges")
                            }),
                    ),
            )
    }
}
