// Settings, taking over the window until it's closed, like Discord's and
// Slack's: the kit's settings pages, with a close button over them.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::group_box::GroupBoxVariant;
use gpui_kit::component::setting::{
    SelectIndex, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{ActiveTheme, IconName, Sizable, h_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyBinding, Rems,
    SharedString, StyleRefinement, Subscription, Window, div, prelude::*,
};

use super::LeaveSettings;
use super::ai_settings::AiSettings;
use super::palette_picker::palette_picker;
use super::parts::CONTROL;
use super::stand_in_name::StandInName;
use crate::appearance::{Appearance, Motion, Palette, TextSize};
use crate::database::schema::{DeviceSettings as DeviceSettingsTable, Settings as SettingsTable};
use crate::database::{Changed, Database};
use crate::model::settings::{self, DeviceSettings};

const KEY_CONTEXT: &str = "SettingsPage";
/// The back button's width and a gap, in rems as the button grows with the
/// text: 40 px at the default size.
const SEARCH_INSET: Rems = Rems(2.5);
const SLIDER_WIDTH: Rems = Rems(15.);
/// Room for "130%", so the slider doesn't move as the number changes.
const PERCENT_WIDTH: Rems = Rems(2.75);

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", LeaveSettings, Some(KEY_CONTEXT))]);
}

pub struct SettingsPage {
    database: Entity<Database>,
    ai_settings: Entity<AiSettings>,
    stand_in_name: Entity<StandInName>,
    text_size: Entity<SliderState>,
    /// The kit keeps the page picked under the settings' id; a new one opens
    /// on `start` instead.
    generation: usize,
    start: SettingsSection,
    /// Whether the AI page shows a model picker for each task, not just the
    /// default.
    show_advanced: bool,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Render for SettingsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .relative()
            .size_full()
            .child(
                Settings::new(("settings", self.generation))
                    .header_style(&StyleRefinement::default().pl(SEARCH_INSET))
                    .with_group_variant(GroupBoxVariant::Outline)
                    .default_selected_index(SelectIndex {
                        page_ix: self.start as usize,
                        group_ix: None,
                    })
                    .page(self.appearance_page())
                    .page(self.ai_page(cx))
                    .page(self.privacy_page()),
            )
            .child(
                // Back is where apps put it, top left: beside the sidebar's
                // search, which `SEARCH_INSET` moves right to make room.
                div().absolute().top_3().left_3().child(
                    Button::new("leave-settings")
                        .ghost()
                        .icon(IconName::ChevronLeft)
                        .tooltip_with_action("Back", &LeaveSettings, None)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(LeaveSettings), cx)
                        }),
                ),
            )
    }
}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsPage {
    pub fn new(
        database: Entity<Database>,
        start: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ai_settings = cx.new(|cx| AiSettings::new(database.clone(), window, cx));
        let stand_in_name = cx.new(|cx| StandInName::new(database.clone(), window, cx));
        let text_size = cx.new(|cx| {
            SliderState::new()
                .min(TextSize::MIN as f32)
                .max(TextSize::MAX as f32)
                .step(TextSize::STEP as f32)
                .default_value(TextSize::current(cx).percent() as f32)
        });
        let subscriptions = vec![
            cx.subscribe(&database, |_, _, changed: &Changed, cx| {
                if changed.touches(SettingsTable) || changed.touches(DeviceSettingsTable) {
                    cx.notify();
                }
            }),
            // Its rows are drawn by the page.
            cx.observe(&ai_settings, |_, _, cx| cx.notify()),
            cx.subscribe(&text_size, |this, _, event: &SliderEvent, cx| match event {
                // The percentage beside it follows the drag.
                SliderEvent::Change(_) => cx.notify(),
                // Applied once let go: applied while dragging, the slider
                // would grow under the pointer.
                SliderEvent::Release(value) => {
                    let size = TextSize::new(value.end());
                    this.database
                        .read(cx)
                        .queue(move |write| settings::set_text_size(write, size));
                }
            }),
        ];
        Self {
            database,
            ai_settings,
            stand_in_name,
            text_size,
            generation: 0,
            start,
            show_advanced: false,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Opens on `section`, wherever it was.
    pub fn show(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.start = section;
        self.generation += 1;
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn opened_on(&self) -> SettingsSection {
        self.start
    }

    fn appearance_page(&self) -> SettingPage {
        let database = self.database.clone();
        let palette_names = |dark: bool| {
            Palette::ALL
                .into_iter()
                .filter(move |palette| palette.is_dark() == dark)
                .map(|palette| SharedString::from(palette.label()))
        };
        let palette = |dark: bool, title: &'static str, description: &'static str| {
            let database = database.clone();
            SettingItem::new(
                title,
                SettingField::render(move |_, _, cx| palette_picker(dark, database.clone(), cx)),
            )
            .description(description)
            .keywords(palette_names(dark).chain(["theme".into(), "color".into()]))
        };
        SettingPage::new("Appearance")
            .icon(IconName::Palette)
            .resettable(false)
            .group(
                SettingGroup::new()
                    .item(
                        SettingItem::new(
                            "Color mode",
                            SettingField::dropdown(
                                Appearance::ALL
                                    .into_iter()
                                    .map(|appearance| {
                                        (appearance.stored().into(), appearance.label().into())
                                    })
                                    .collect(),
                                |cx| Appearance::current(cx).stored().into(),
                                {
                                    let database = database.clone();
                                    move |key, cx| {
                                        if let Some(appearance) = Appearance::from_stored(&key) {
                                            database.read(cx).queue(move |write| {
                                                settings::set_appearance(write, appearance)
                                            });
                                        }
                                    }
                                },
                            ),
                        )
                        .description("Match system follows your desktop's light or dark setting.")
                        .keywords(["theme", "light", "dark"]),
                    )
                    .item(palette(
                        false,
                        "Light palette",
                        "The colors Kron uses while it's light.",
                    ))
                    .item(palette(
                        true,
                        "Dark palette",
                        "The colors Kron uses while it's dark.",
                    ))
                    .item(
                        SettingItem::new(
                            "Animations",
                            SettingField::dropdown(
                                Motion::ALL
                                    .into_iter()
                                    .map(|motion| (motion.stored().into(), motion.label().into()))
                                    .collect(),
                                |cx| Motion::current(cx).stored().into(),
                                move |key, cx| {
                                    if let Some(motion) = Motion::from_stored(&key) {
                                        database.read(cx).queue(move |write| {
                                            settings::set_motion(write, motion)
                                        });
                                    }
                                },
                            ),
                        )
                        .description(
                            "Reduced stops things sliding, like the sidebar collapsing. Match \
                             system follows your desktop's reduce-animation setting.",
                        )
                        .keywords(["motion"]),
                    )
                    .item({
                        let slider = self.text_size.clone();
                        SettingItem::new(
                            "Text size",
                            SettingField::render(move |_, _, cx| text_size_slider(&slider, cx)),
                        )
                        .description(
                            "Buttons and fields grow with it. Kept for this computer only, \
                             as it depends on the screen.",
                        )
                        .keywords(["font", "zoom", "scale"])
                    }),
            )
    }

    /// The providers set up, each with its own key, the model each task
    /// runs on, and the name sent in place of the user's.
    fn ai_page(&self, cx: &mut Context<Self>) -> SettingPage {
        let ai_settings = self.ai_settings.clone();
        // A row like the others, with nothing on its right: the buttons to
        // add go under the list.
        let heading = SettingItem::new("AI services", SettingField::render(|_, _, _| div()))
            .description(
                "Keys are kept in your system keyring, never in Kron's data. Your name and \
                 contact details are hidden before anything is sent.",
            )
            .keywords(["api key", "credentials", "keyring", "ollama", "server"]);
        let add = {
            let ai_settings = ai_settings.clone();
            SettingItem::render(move |_, _, cx| {
                ai_settings.update(cx, |settings, cx| settings.render_add(cx))
            })
        };
        let providers = self.ai_settings.read(cx).providers();
        let listed: Vec<_> = providers
            .iter()
            .map(|provider| {
                let ai_settings = ai_settings.clone();
                let row = provider.clone();
                let item = SettingItem::new(
                    provider.name.clone(),
                    SettingField::render(move |_, _, cx| {
                        ai_settings
                            .update(cx, |settings, cx| settings.render_provider(row.clone(), cx))
                    }),
                );
                match &provider.base_url {
                    Some(url) => item.description(url.clone()),
                    None => item,
                }
            })
            .collect();
        let empty = providers.is_empty().then(|| {
            SettingItem::render(|_, _, cx| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("No AI services yet. Add one to find facts and write résumés.")
            })
        });
        let picker = |index: usize, title: &'static str, description: &'static str| {
            let ai_settings = ai_settings.clone();
            SettingItem::new(
                title,
                SettingField::render(move |_, _, cx| ai_settings.read(cx).render_picker(index)),
            )
            .description(description)
            .keywords(["model"])
        };
        let show_advanced = self.show_advanced;
        let advanced = {
            let page = cx.entity();
            SettingItem::new(
                "Advanced",
                SettingField::render(move |_, _, _| {
                    let page = page.clone();
                    Button::new("show-advanced")
                        .label(if show_advanced { "Hide" } else { "Show" })
                        .icon(if show_advanced {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        })
                        .outline()
                        .with_size(CONTROL)
                        .on_click(move |_, _, cx| {
                            page.update(cx, |page, cx| {
                                page.show_advanced = !page.show_advanced;
                                cx.notify();
                            })
                        })
                }),
            )
            .description("A model of its own for finding facts and for writing résumés.")
            .keywords(["model"])
        };
        let task_pickers = show_advanced.then(|| {
            [
                picker(
                    1,
                    "Finding facts",
                    "Copies the facts out of your documents. A fast, cheap model does it well.",
                ),
                picker(
                    2,
                    "Writing résumés",
                    "Picks and words the facts for a job, then checks each reworded line.",
                ),
            ]
        });
        SettingPage::new("AI")
            .icon(gpui_kit::assets::IconName::Sparkles)
            .resettable(false)
            .group(
                SettingGroup::new()
                    .item(heading)
                    .items(empty)
                    .items(listed)
                    // Under the list, where the eye ends up, not beside the
                    // heading.
                    .item(add),
            )
            .group(
                SettingGroup::new()
                    .item(picker(
                        0,
                        "Default",
                        "Used for everything without a model of its own.",
                    ))
                    .item(advanced)
                    .items(task_pickers.into_iter().flatten()),
            )
    }

    /// What's hidden from the AI, and what's sent in its place.
    fn privacy_page(&self) -> SettingPage {
        let stand_in_name = self.stand_in_name.clone();
        let reading = self.database.clone();
        let writing = self.database.clone();
        SettingPage::new("Privacy")
            .icon(gpui_kit::assets::IconName::Shield)
            .resettable(false)
            .group(
                SettingGroup::new().item(
                    SettingItem::new(
                        "Your name is sent as",
                        SettingField::render(move |_, _, _| stand_in_name.clone()),
                    )
                    .description(
                        "A made-up name the AI sees in place of yours, so it reads your \
                         documents as written. Yours is put back in what comes back.",
                    )
                    .keywords(["stand-in", "redaction", "personal"]),
                ),
            )
            .group(
                SettingGroup::new().item(
                    SettingItem::new(
                        "Check for updates",
                        SettingField::switch(
                            move |cx| {
                                DeviceSettings::read(reading.read(cx).device_connection())
                                    .map(|device| device.check_for_updates)
                                    .unwrap_or_else(|error| {
                                        eprintln!(
                                            "settings: couldn't read the update setting: {error}"
                                        );
                                        true
                                    })
                            },
                            move |check, cx| {
                                writing.read(cx).queue(move |write| {
                                    settings::set_check_for_updates(write, check)
                                });
                            },
                        ),
                    )
                    .description(
                        "On start, Kron asks GitHub whether a newer version is out. Nothing \
                         else is sent.",
                    )
                    .keywords(["update", "version", "github"]),
                ),
            )
    }
}

/// Settings' pages, in the order they're listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsSection {
    Appearance,
    Ai,
}

/// The text size slider, with the percentage it's at beside it.
fn text_size_slider(slider: &Entity<SliderState>, cx: &App) -> AnyElement {
    let size = TextSize::new(slider.read(cx).value().end());
    h_flex()
        .id("text-size")
        .w(SLIDER_WIDTH)
        .gap_3()
        .child(Slider::new(slider).flex_1())
        .child(
            div()
                .w(PERCENT_WIDTH)
                .text_right()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{}%", size.percent())),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::testing;
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, px};

    #[test]
    fn choosing_a_palette_saves_it_and_closes_the_popover() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_sample(&mut app);
        let (_, cx) = app.add_window_view(|window, cx| {
            SettingsPage::new(database.clone(), SettingsSection::Appearance, window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.click("choose-light-palette", cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(window.find("palette-clay").visible());
            window.click("palette-clay", cx);
        });
        testing::settle(cx, &database);
        let stored = database.read_with(cx, |database, _| {
            settings::Settings::read(database.connection())
        });
        assert_eq!(
            stored.map(|settings| settings.palettes.light).ok(),
            Some(Palette::Clay)
        );
        cx.update(|window, _| {
            assert!(
                window
                    .try_find("palette-clay")
                    .is_none_or(|element| !element.visible())
            )
        });
    }

    #[test]
    fn back_is_at_the_top_left() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_sample(&mut app);
        let (_, cx) = app.add_window_view(|window, cx| {
            SettingsPage::new(database, SettingsSection::Appearance, window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, _| {
            let back = window.find("leave-settings").bounds();
            assert!(
                back.left() < px(20.) && back.top() < px(20.),
                "back is at the top left: {back:?}"
            );
        });
    }

    #[test]
    fn showing_a_section_opens_its_page() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_sample(&mut app);
        let (page, cx) = app.add_window_view(|window, cx| {
            SettingsPage::new(database, SettingsSection::Appearance, window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, _| assert!(window.find("choose-dark-palette").visible()));
        page.update(cx, |page, cx| page.show(SettingsSection::Ai, cx));
        cx.run_until_parked();
        cx.update(|window, _| {
            assert!(window.try_find("choose-dark-palette").is_none());
            assert!(window.find("add-provider").visible());
            assert!(
                window.try_find("save-stand-in").is_none(),
                "the stand-in name is under Privacy"
            );
        });
    }

    #[test]
    fn the_per_task_model_pickers_are_hidden_until_advanced_is_opened() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_sample(&mut app);
        let (_, cx) = app.add_window_view(|window, cx| {
            SettingsPage::new(database, SettingsSection::Ai, window, cx)
        });
        cx.run_until_parked();
        let task_pickers =
            |window: &Window| [1_usize, 2].map(|index| window.try_find(("model", index)).is_some());
        cx.update(|window, cx| {
            assert!(
                window.find(("model", 0_usize)).visible(),
                "the default is shown"
            );
            assert_eq!(task_pickers(window), [false, false]);
            window.click("show-advanced", cx);
        });
        cx.run_until_parked();
        cx.update(|window, _| assert_eq!(task_pickers(window), [true, true]));
    }

    #[test]
    fn the_text_size_is_saved_once_the_slider_is_let_go() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_sample(&mut app);
        let (page, cx) = app.add_window_view(|window, cx| {
            SettingsPage::new(database.clone(), SettingsSection::Appearance, window, cx)
        });
        cx.run_until_parked();
        let saved = |cx: &mut gpui_kit::VisualTestContext| {
            database.read_with(cx, |database, _| {
                crate::model::settings::DeviceSettings::read(database.device_connection())
                    .map(|device| device.text_size.percent())
                    .ok()
            })
        };
        let slider = page.read_with(cx, |page, _| page.text_size.clone());
        slider.update(cx, |_, cx| cx.emit(SliderEvent::Change(115.0.into())));
        testing::settle(cx, &database);
        assert_eq!(saved(cx), Some(100), "not while dragging");
        slider.update(cx, |_, cx| cx.emit(SliderEvent::Release(115.0.into())));
        testing::settle(cx, &database);
        assert_eq!(saved(cx), Some(115));
    }
}
