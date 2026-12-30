use std::{io, time::Duration};

use gpui::{
    AnyElement, Context, Entity, IntoElement, ScrollHandle, SharedString, WeakEntity, Window, div,
    prelude::*, px,
};
use gpui_base::{
    Button, Tab, Tabs,
    motion::{Transition, transition},
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IndexPath, WindowExt,
    input::{Input, InputEvent, InputState, NumberInput, NumberInputEvent, StepAction},
    scroll::ScrollableElement,
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    switch::Switch,
};
use gpui_kit_assets::IconName;
use windows_sys::Win32::Foundation::ERROR_CANCELLED;

use crate::{
    appearance::Palette,
    preferences::{Appearance, Language, Locale, Preferences, is_elevated, relaunch_elevated},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Appearance,
    Permissions,
}

const SECTIONS: [Section; 2] = [Section::Appearance, Section::Permissions];

impl Section {
    fn title(self, locale: Locale) -> &'static str {
        match self {
            Self::Appearance => locale.text("语言与外观", "Language and appearance"),
            Self::Permissions => locale.text("权限", "Permissions"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Globe,
            Self::Permissions => IconName::Shield,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Setting {
    Language,
    Theme,
    Size,
    InterfaceFont,
    MonoFont,
    Administrator,
}

const ITEMS: [Setting; 6] = [
    Setting::Language,
    Setting::Theme,
    Setting::Size,
    Setting::InterfaceFont,
    Setting::MonoFont,
    Setting::Administrator,
];

impl Setting {
    fn section(self) -> Section {
        if self == Self::Administrator {
            Section::Permissions
        } else {
            Section::Appearance
        }
    }

    fn title(self, locale: Locale) -> &'static str {
        match self {
            Self::Language => locale.text("界面语言", "Interface language"),
            Self::Theme => locale.text("主题", "Theme"),
            Self::Size => locale.text("字体大小", "Font size"),
            Self::InterfaceFont => locale.text("界面字体", "Interface font"),
            Self::MonoFont => locale.text("等宽字体", "Monospace font"),
            Self::Administrator => locale.text("管理员运行", "Run as administrator"),
        }
    }

    fn detail(self, locale: Locale) -> Option<&'static str> {
        match self {
            Self::Language | Self::Theme | Self::Administrator => None,
            Self::Size => Some(locale.text(
                "基础字号 12–24 px，标题与辅助文字按比例调整。",
                "Base text size from 12 to 24 px. Headings and secondary text scale with it.",
            )),
            Self::InterfaceFont => Some(locale.text(
                "用于全部界面文字，缺少的字符改用系统字体显示。",
                "Used for interface text. Missing glyphs use the system fallback.",
            )),
            Self::MonoFont => Some(locale.text(
                "用于 IPv4、MAC 地址和开放端口。",
                "Used for IPv4 addresses, MAC addresses and open ports.",
            )),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Language => IconName::Globe,
            Self::Theme => IconName::Contrast,
            Self::Size => IconName::CaseSensitive,
            Self::InterfaceFont => IconName::Type,
            Self::MonoFont => IconName::Code,
            Self::Administrator => IconName::Shield,
        }
    }

    fn font(self, prefs: &Preferences) -> &str {
        if self == Self::InterfaceFont {
            &prefs.ui_font
        } else {
            &prefs.mono_font
        }
    }

    fn set_font(self, prefs: &mut Preferences, family: String) {
        if self == Self::InterfaceFont {
            prefs.ui_font = family;
        } else {
            prefs.mono_font = family;
        }
    }
}

#[derive(Clone)]
struct LanguageChoice {
    label: &'static str,
    value: Language,
}

impl SelectItem for LanguageChoice {
    type Value = Language;
    fn title(&self) -> SharedString {
        self.label.into()
    }
    fn value(&self) -> &Language {
        &self.value
    }
}

fn languages(locale: Locale) -> Vec<LanguageChoice> {
    vec![
        LanguageChoice {
            label: locale.text("跟随系统", "System default"),
            value: Language::System,
        },
        LanguageChoice {
            label: "简体中文",
            value: Language::Chinese,
        },
        LanguageChoice {
            label: "English",
            value: Language::English,
        },
    ]
}

type LanguagePicker = SelectState<SearchableVec<LanguageChoice>>;

enum Notice {
    ReadError(String),
    SaveError(String),
    ElevationError(String),
    ElevationCancelled,
}

impl Notice {
    fn text(&self, locale: Locale) -> String {
        match self {
            Self::ReadError(error) => format!(
                "{} {error}",
                locale.text(
                    "无法读取设置，已加载默认值。",
                    "Could not read settings. Defaults loaded."
                )
            ),
            Self::SaveError(error) => format!(
                "{} {error}",
                locale.text(
                    "设置已应用到本次运行，但无法保存。",
                    "Settings applied for this session. Saving failed."
                )
            ),
            Self::ElevationError(error) => format!(
                "{} {error}",
                locale.text(
                    "无法以管理员身份启动。",
                    "Could not start as administrator."
                )
            ),
            Self::ElevationCancelled => locale
                .text("已取消管理员授权。", "Administrator request cancelled.")
                .to_owned(),
        }
    }
}

pub struct SettingsPage {
    language: Entity<LanguagePicker>,
    font_size: Entity<InputState>,
    search: Entity<InputState>,
    scroll: ScrollHandle,
    section: Section,
    elevated: bool,
    restarting: bool,
    notice: Option<Notice>,
}

impl SettingsPage {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        read_error: Option<String>,
        elevation_error: Option<io::Error>,
    ) -> Self {
        let prefs = cx.global::<Preferences>().clone();
        let choices = languages(prefs.locale());
        let selected = choices
            .iter()
            .position(|choice| choice.value == prefs.language)
            .map(IndexPath::new);
        let language =
            cx.new(|cx| SelectState::new(SearchableVec::new(choices), selected, window, cx));
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(prefs.locale().text("搜索设置", "Search settings"))
        });
        let font_size =
            cx.new(|cx| InputState::new(window, cx).default_value(prefs.font_size.to_string()));

        cx.subscribe_in(
            &language,
            window,
            |this, _, event: &SelectEvent<SearchableVec<LanguageChoice>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.commit(window, cx, |prefs| prefs.language = *value);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &font_size,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let size = input
                        .read(cx)
                        .value()
                        .trim()
                        .parse::<u8>()
                        .ok()
                        .unwrap_or(cx.global::<Preferences>().font_size);
                    this.set_font_size(size, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &font_size,
            window,
            |this, input, event: &NumberInputEvent, window, cx| {
                let size = input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .unwrap_or(cx.global::<Preferences>().font_size);
                let size = match event {
                    NumberInputEvent::Step(StepAction::Decrement) => size.saturating_sub(1),
                    NumberInputEvent::Step(StepAction::Increment) => size.saturating_add(1),
                };
                this.set_font_size(size, window, cx);
            },
        )
        .detach();
        let scroll = ScrollHandle::new();
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.scroll.scroll_to_top_of_item(0);
                cx.notify();
            }
        })
        .detach();
        Self {
            language,
            font_size,
            search,
            scroll,
            section: Section::Appearance,
            elevated: is_elevated(),
            restarting: false,
            notice: elevation_error
                .map(Self::elevation_notice)
                .or_else(|| read_error.map(Notice::ReadError)),
        }
    }

    fn commit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Preferences),
    ) {
        let previous = cx.global::<Preferences>().clone();
        let mut prefs = previous.clone();
        edit(&mut prefs);
        if prefs == previous {
            return;
        }
        self.notice = prefs
            .save()
            .err()
            .map(|error| Notice::SaveError(error.to_string()));
        if previous.language != prefs.language {
            self.language.update(cx, |picker, cx| {
                picker.set_items(SearchableVec::new(languages(prefs.locale())), window, cx);
                picker.set_selected_value(&prefs.language, window, cx);
            });
            self.search.update(cx, |search, cx| {
                search.set_placeholder(
                    prefs.locale().text("搜索设置", "Search settings"),
                    window,
                    cx,
                )
            });
        }
        prefs.apply(window, cx);
        cx.set_global(prefs);
        cx.notify();
    }

    fn set_font_size(&mut self, size: u8, window: &mut Window, cx: &mut Context<Self>) {
        let size = size.clamp(12, 24);
        self.commit(window, cx, |prefs| prefs.font_size = size);
        let value = size.to_string();
        if self.font_size.read(cx).value().as_str() != value {
            self.font_size
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn elevation_notice(error: io::Error) -> Notice {
        if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            Notice::ElevationCancelled
        } else {
            Notice::ElevationError(error.to_string())
        }
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        if self.elevated || self.restarting {
            return;
        }
        self.restarting = true;
        self.notice = None;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async { relaunch_elevated(true) });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            let _ = entity.update(cx, |this, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => {
                    this.restarting = false;
                    this.notice = Some(Self::elevation_notice(error));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_fonts(&self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.entity().downgrade();
        let picker = cx.new(|cx| FontPicker::new(setting, owner, window, cx));
        let title = setting.title(Locale::get(cx));
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title).width(px(560.)).child(picker.clone())
        });
    }

    fn control(
        &self,
        setting: Setting,
        prefs: &Preferences,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = prefs.locale();
        match setting {
            Setting::Language => div()
                .w(px(146.))
                .child(
                    Select::new(&self.language)
                        .accessibility_label(setting.title(locale))
                        .bg(palette.control)
                        .rounded(px(4.)),
                )
                .into_any_element(),
            Setting::Theme => div()
                .flex()
                .items_center()
                .p(px(2.))
                .gap(px(2.))
                .border_1()
                .border_color(palette.border)
                .rounded(px(6.))
                .bg(palette.control)
                .children(
                    [
                        (Appearance::System, locale.text("跟随系统", "System")),
                        (Appearance::Light, locale.text("浅色", "Light")),
                        (Appearance::Dark, locale.text("深色", "Dark")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (mode, label))| {
                        let selected = prefs.appearance == mode;
                        Button::new(("appearance", index))
                            .h(px(24.))
                            .px(px(9.))
                            .rounded(px(4.))
                            .text_color(if selected {
                                palette.text
                            } else {
                                palette.muted
                            })
                            .when(selected, |button| button.bg(palette.selected))
                            .hover(|style| {
                                style.bg(if selected {
                                    palette.selected
                                } else {
                                    palette.hover
                                })
                            })
                            .accessibility_label(label)
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.commit(window, cx, |prefs| prefs.appearance = mode);
                            }))
                    }),
                )
                .into_any_element(),
            Setting::Size => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div().w(px(70.)).child(
                        NumberInput::new(&self.font_size)
                            .accessibility_label(setting.title(locale))
                            .bg(palette.control)
                            .rounded(px(4.)),
                    ),
                )
                .child("px")
                .child(
                    reset_button(
                        "reset-size",
                        prefs.font_size == Preferences::default().font_size,
                        locale,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.set_font_size(Preferences::default().font_size, window, cx)
                    })),
                )
                .into_any_element(),
            Setting::InterfaceFont | Setting::MonoFont => {
                let family = if setting == Setting::InterfaceFont {
                    &cx.theme().font_family
                } else {
                    &cx.theme().mono_font_family
                };
                let label = if setting.font(prefs).is_empty() {
                    format!("{} ({family})", locale.text("默认", "Default"))
                } else {
                    family.to_string()
                };
                let id = if setting == Setting::InterfaceFont {
                    "interface-font"
                } else {
                    "mono-font"
                };
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        plain_button(id, palette)
                            .accessibility_label(format!("{} {label}", setting.title(locale)))
                            .gap(px(10.))
                            .child(
                                div()
                                    .max_w(px(230.))
                                    .truncate()
                                    .font_family(family.clone())
                                    .child(label),
                            )
                            .child(
                                Icon::new(IconName::ChevronRight)
                                    .size(px(12.))
                                    .text_color(palette.muted),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_fonts(setting, window, cx)
                            })),
                    )
                    .child(
                        reset_button(
                            if setting == Setting::InterfaceFont {
                                "reset-interface"
                            } else {
                                "reset-mono"
                            },
                            setting.font(prefs).is_empty(),
                            locale,
                            palette,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.commit(window, cx, |prefs| {
                                    setting.set_font(prefs, String::new())
                                });
                            },
                        )),
                    )
                    .into_any_element()
            }
            Setting::Administrator => div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(10.))
                .child(
                    plain_button("restart-admin", palette)
                        .disabled(self.elevated || self.restarting)
                        .child(if self.restarting {
                            locale.text("等待管理员授权", "Waiting for approval")
                        } else {
                            locale.text("以管理员身份重新启动", "Restart as administrator")
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
                )
                .child(
                    Switch::new("admin-on-launch")
                        .checked(prefs.launch_elevated)
                        .accessibility_label(locale.text(
                            "启动时请求管理员权限",
                            "Request administrator privileges on launch",
                        ))
                        .disabled(self.restarting)
                        .on_click(cx.listener(|this, enabled: &bool, window, cx| {
                            this.commit(window, cx, |prefs| prefs.launch_elevated = *enabled);
                        })),
                )
                .into_any_element(),
        }
    }

    fn card(
        &self,
        setting: Setting,
        prefs: &Preferences,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = prefs.locale();
        let (admin_note, privilege_status) = if setting == Setting::Administrator {
            (
                Some(locale.text(
                    "开启后，启动时由 Windows 请求管理员权限。",
                    "Windows requests administrator privileges on launch when enabled.",
                )),
                Some(if self.elevated {
                    locale.text("当前已提升", "Currently elevated")
                } else {
                    locale.text("当前为标准权限", "Currently standard privileges")
                }),
            )
        } else {
            (None, None)
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_x(px(16.))
            .gap_y(px(8.))
            .px(px(16.))
            .py(px(12.))
            .min_h(px(68.))
            .border_1()
            .border_color(palette.border)
            .rounded(px(6.))
            .bg(palette.card)
            .child(
                div()
                    .flex()
                    .flex_grow(1.)
                    .flex_basis(px(176.))
                    .min_w_0()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(20.))
                            .flex_shrink_0()
                            .child(
                                Icon::new(setting.icon())
                                    .size(px(20.))
                                    .text_color(palette.text),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(setting.title(locale))
                                    .when_some(privilege_status, |row, status| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .border_1()
                                                .border_color(palette.border)
                                                .rounded_full()
                                                .text_size(cx.theme().font_size * 0.85)
                                                .text_color(palette.muted)
                                                .child(status),
                                        )
                                    }),
                            )
                            .when_some(
                                admin_note.or_else(|| setting.detail(locale)),
                                |column, description| {
                                    column.child(
                                        div()
                                            .text_size(cx.theme().font_size * (12. / 13.))
                                            .text_color(palette.muted)
                                            .child(description),
                                    )
                                },
                            ),
                    ),
            )
            .child(self.control(setting, prefs, palette, cx))
            .into_any_element()
    }
}

fn plain_button(id: impl Into<gpui::ElementId>, palette: Palette) -> Button {
    Button::new(id)
        .h(px(32.))
        .px(px(11.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(palette.border)
        .text_color(palette.text)
        .bg(palette.control)
        .hover(|style| style.bg(palette.hover))
        .styles(|styles| styles.disabled(|style| style.text_color(palette.muted).opacity(0.65)))
}

fn reset_button(id: &'static str, disabled: bool, locale: Locale, palette: Palette) -> Button {
    plain_button(id, palette)
        .disabled(disabled)
        .child(locale.text("恢复默认", "Reset to default"))
}

fn search_input(input: &Entity<InputState>, label: &'static str, palette: Palette) -> Input {
    Input::new(input)
        .aria_label(label)
        .prefix(
            Icon::new(IconName::Search)
                .size(px(16.))
                .text_color(palette.muted),
        )
        .cleanable(true)
        .h(px(32.))
        .bg(palette.control)
        .rounded(px(4.))
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = cx.global::<Preferences>().clone();
        let locale = prefs.locale();
        let palette = Palette::new(cx.theme().is_dark());
        let query = self.search.read(cx).value().trim().to_lowercase();
        let groups: Vec<_> = SECTIONS
            .into_iter()
            .filter_map(|section| {
                let items: Vec<_> = ITEMS
                    .into_iter()
                    .filter(|item| {
                        item.section() == section
                            && query.split_whitespace().all(|term| {
                                [
                                    section.title(locale),
                                    item.title(locale),
                                    item.detail(locale).unwrap_or(""),
                                ]
                                .iter()
                                .any(|text| text.to_lowercase().contains(term))
                            })
                    })
                    .collect();
                (!items.is_empty()).then_some((section, items))
            })
            .collect();
        let selected = groups
            .iter()
            .position(|(section, _)| *section == self.section)
            .unwrap_or(0);
        let width = f32::from(window.viewport_size().width);
        let show_rail = width >= 900.;
        let content = (780. + (width - 992.).max(0.) / 2.).min(960.);
        let frame = if show_rail { content + 212. } else { 992. };
        let search_label = locale.text("搜索设置", "Search settings");
        let rail_mark = transition(
            "settings-rail-indicator",
            selected as f32 * 38.,
            Transition::new(Duration::from_millis(250)),
            window,
            cx,
        );
        let rail = || {
            div()
                .w(px(180.))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(8.))
                .pt(px(4.))
                .child(search_input(&self.search, search_label, palette))
                .child(
                    Tabs::new("settings-sections")
                        .axis(gpui::Axis::Vertical)
                        .relative()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .when(!groups.is_empty(), |tabs| {
                            tabs.child(
                                div()
                                    .absolute()
                                    .top(px(rail_mark))
                                    .left_0()
                                    .right_0()
                                    .h(px(36.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.control)
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top(px(8.))
                                            .w(px(3.))
                                            .h(px(18.))
                                            .rounded(px(2.))
                                            .bg(palette.accent),
                                    ),
                            )
                        })
                        .children(groups.iter().enumerate().map(|(index, (section, items))| {
                            let section = *section;
                            let count = items.len();
                            let current = index == selected;
                            Tab::new(("settings-section", index))
                                .selected(current)
                                .accessibility_label(section.title(locale))
                                .h(px(36.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .pl(px(14.))
                                .pr(px(12.))
                                .text_color(if current { palette.text } else { palette.muted })
                                .when(!current, |tab| {
                                    tab.hover(|style| {
                                        style.bg(palette.hover).text_color(palette.text)
                                    })
                                })
                                .child(Icon::new(section.icon()).size(px(16.)))
                                .child(div().flex_1().truncate().child(section.title(locale)))
                                .when(!query.is_empty(), |tab| {
                                    tab.child(div().text_sm().child(count.to_string()))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.section = section;
                                    this.scroll.scroll_to_top_of_item(index);
                                    cx.notify();
                                }))
                        })),
                )
        };
        let rail = show_rail.then(|| {
            let left = ((width - frame) / 2.).max(16.);
            rail().absolute().left(px(left)).top_0()
        });
        let rail_offset = if show_rail { 212. } else { 0. };
        let centered = || {
            div()
                .w_full()
                .max_w(px(frame))
                .pl(px(rail_offset))
                .flex_shrink_0()
        };
        let scrolling_content = div()
            .id("settings-content")
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(16.))
            .pb(px(32.))
            .children(
                groups
                    .iter()
                    .enumerate()
                    .map(|(index, (section, settings))| {
                        centered()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .pt(px(if index == 0 { 10. } else { 28. }))
                            .child(
                                div()
                                    .mb(px(6.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(cx.theme().font_size * (14. / 13.))
                                    .child(section.title(locale)),
                            )
                            .children(
                                settings
                                    .iter()
                                    .copied()
                                    .map(|setting| self.card(setting, &prefs, palette, cx)),
                            )
                    }),
            )
            .when(groups.is_empty(), |body| {
                body.child(
                    centered()
                        .pt(px(28.))
                        .text_color(palette.muted)
                        .child(locale.text("没有匹配的设置", "No matching settings")),
                )
            })
            .when_some(self.notice.as_ref(), |body, notice| {
                body.child(
                    centered().mt(px(8.)).child(
                        div()
                            .p_3()
                            .rounded(px(6.))
                            .bg(palette.card)
                            .text_color(palette.muted)
                            .child(notice.text(locale)),
                    ),
                )
            })
            .vertical_scrollbar(&self.scroll);

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when(!show_rail, |page| {
                page.child(div().px(px(16.)).pb(px(8.)).child(search_input(
                    &self.search,
                    search_label,
                    palette,
                )))
            })
            .child(scrolling_content)
            .children(rail)
    }
}

struct FontPicker {
    setting: Setting,
    owner: WeakEntity<SettingsPage>,
    search: Entity<InputState>,
    families: Vec<String>,
}

impl FontPicker {
    fn new(
        setting: Setting,
        owner: WeakEntity<SettingsPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text_system = cx.text_system();
        let mut families = text_system.all_font_names();
        if setting == Setting::MonoFont {
            families.retain(|family| {
                let id = text_system.resolve_font(&gpui::font(family.clone()));
                let advance = |letter| {
                    text_system
                        .advance(id, px(16.), letter)
                        .ok()
                        .map(|size| size.width)
                };
                advance('i').is_some_and(|width| {
                    width > px(0.) && advance('W') == Some(width) && advance('0') == Some(width)
                })
            });
        }
        families.sort_by_cached_key(|family| family.to_lowercase());
        families.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        let locale = Locale::get(cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(locale.text("搜索字体", "Search fonts"))
        });
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            setting,
            owner,
            search,
            families,
        }
    }
}

impl Render for FontPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = Locale::get(cx);
        let palette = Palette::new(cx.theme().is_dark());
        let query = self.search.read(cx).value().trim().to_lowercase();
        let prefs = cx.global::<Preferences>();
        let selected = self.setting.font(prefs).to_owned();
        let setting = self.setting;
        let family_rows = self
            .families
            .iter()
            .enumerate()
            .filter(|(_, family)| family.to_lowercase().contains(&query));
        let height = f32::from(window.viewport_size().height * 0.55).min(400.);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(search_input(
                &self.search,
                locale.text("搜索字体", "Search fonts"),
                palette,
            ))
            .child(
                div()
                    .id("font-families")
                    .h(px(height))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(family_rows.map(|(index, family)| {
                        let active = selected.eq_ignore_ascii_case(family);
                        let family = family.clone();
                        let owner = self.owner.clone();
                        Button::new(("font-family", index))
                            .h(px(36.))
                            .px(px(10.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .rounded(px(4.))
                            .hover(|style| style.bg(palette.hover))
                            .child(
                                div()
                                    .font_family(family.clone())
                                    .truncate()
                                    .child(family.clone()),
                            )
                            .when(active, |button| {
                                button.child(
                                    Icon::new(IconName::Check)
                                        .size(px(14.))
                                        .text_color(palette.accent),
                                )
                            })
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |owner, cx| {
                                    owner.commit(window, cx, |prefs| {
                                        setting.set_font(prefs, family.clone())
                                    });
                                });
                                window.close_dialog(cx);
                            })
                    })),
            )
    }
}
